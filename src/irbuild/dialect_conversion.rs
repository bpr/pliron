// SPDX-License-Identifier: Apache-2.0
// Copyright (c) The pliron contributors

//! Utilities for dialect conversion style rewrites.
//! Similar in spirit to MLIR dialect conversion, but intentionally simpler:
//! - no unrealized conversion casts,
//! - definitions are converted before their uses, except in graph regions.
//!
//! A [ConversionTarget] says which operations are legal after conversion, as in
//! MLIR. [apply_full_conversion] and [apply_partial_conversion] leave legal
//! operations unconverted and, once conversion is done, fail at the first
//! operation left that the target rejects. Unlike MLIR's conversion driver:
//! - legality is checked once, after all rewrites, rather than per rewrite,
//! - a failed conversion is not rolled back,
//! - there is no analysis conversion (MLIR's `applyAnalysisConversion`).

use core::{cell::Ref, ops::ControlFlow};

use alloc::{
    boxed::Box,
    collections::vec_deque::VecDeque,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use thiserror::Error;

use crate::{
    arg_err_noloc,
    basic_block::BasicBlock,
    common_traits::Named,
    context::{Context, Ptr},
    dialect::DialectName,
    graph::walkers::{
        IRNode, WALKCONFIG_PREORDER_FORWARD,
        interruptible::{WalkResult, immutable::walk_op, walk_advance, walk_break, walk_skip},
    },
    irbuild::{
        IRStatus,
        inserter::{Inserter, OpInsertionPoint},
        listener::{Recorder, RecorderEvent},
        rewriter::{IRRewriter, Rewriter},
    },
    irfmt::printers::list_with_sep,
    op::{Op, OpId},
    operation::{OpDbg, Operation},
    pass::{AnalysisManager, Pass, PassResult},
    printable::{ListSeparator, Printable},
    result::Result,
    r#type::{Type, TypeHandle, Typed},
    utils::{
        table::{HMap, HSet},
        vec_exns::VecExtns,
    },
    value::{DefiningEntity, Value},
    verify_err,
};

/// A rewriter that uses the [Recorder] listener.
pub type DialectConversionRewriter = IRRewriter<Recorder>;

/// Additional type information for operation operands during conversion.
///
/// For each operand, we track a history of previously observed types during conversion.
/// This allows conversion patterns access to evolution of operand types,
/// rather than just the current type. The most recent type before conversion,
/// for each operand, is the last entry.
#[derive(Clone, Default)]
pub struct OperandsInfo(Vec<(Value, Vec<TypeHandle>)>);

impl Printable for OperandsInfo {
    fn fmt(
        &self,
        ctx: &Context,
        state: &crate::printable::State,
        f: &mut core::fmt::Formatter<'_>,
    ) -> core::fmt::Result {
        write!(f, "[")?;
        for (opd_idx, (opd, previous_types)) in self.0.iter().enumerate() {
            write!(
                f,
                "{{Operand: {}, current type: {}, previous types: [{}]}}",
                opd.print(ctx, state),
                opd.get_type(ctx).print(ctx, state),
                list_with_sep(previous_types, ListSeparator::CharSpace(',')).print(ctx, state),
            )?;
            if opd_idx != self.0.len() - 1 {
                write!(f, ", ")?;
            }
        }
        write!(f, "]")?;
        Ok(())
    }
}

impl OperandsInfo {
    pub fn new(operands: Vec<(Value, Vec<TypeHandle>)>) -> Self {
        Self(operands)
    }

    /// Lookup the most recent (excluding current) `T: Type` recorded for an operand, if any.
    pub fn lookup_most_recent_of_type<'a, T: Type>(
        &self,
        ctx: &'a Context,
        opd: Value,
    ) -> Option<Ref<'a, T>> {
        self.0
            .iter()
            .find(|(operand, _)| *operand == opd)
            .and_then(|(_, previous_types)| {
                previous_types.iter().rev().find_map(|ty| {
                    let ty_ref = ty.deref(ctx);
                    Ref::filter_map(ty_ref, |ty_ref| ty_ref.downcast_ref::<T>()).ok()
                })
            })
    }

    /// Lookup the most recent type (excluding current) recorded for an operand, if any.
    pub fn lookup_most_recent_type(&self, opd: Value) -> Option<TypeHandle> {
        self.0
            .iter()
            .find(|(operand, _)| *operand == opd)
            .and_then(|(_, previous_types)| previous_types.last().cloned())
    }

    /// Lookup the full history of types (excluding current) recorded for an operand,
    /// ordered from oldest to newest.
    pub fn lookup_operand_history(&self, opd: Value) -> Vec<TypeHandle> {
        self.0
            .iter()
            .find(|(operand, _)| *operand == opd)
            .map(|(_, previous_types)| previous_types.clone())
            .unwrap_or_default()
    }
}

/// Interface for dialect conversion matching and rewriting.
pub trait DialectConversion {
    /// Should this operation be converted?
    fn can_convert_op(&self, ctx: &Context, op: Ptr<Operation>) -> bool;

    /// Should a value's type `ty` be converted?
    fn can_convert_type(&self, _ctx: &Context, _ty: TypeHandle) -> bool {
        false
    }

    /// Convert a value's type `ty` and return the converted type.
    ///
    /// Called only when [Self::can_convert_type] returns true for `ty`.
    fn convert_type(&mut self, _ctx: &mut Context, ty: TypeHandle) -> Result<TypeHandle> {
        Ok(ty)
    }

    /// Rewrite the operation.
    ///
    /// Insertion point is set to be before the operation being rewritten.
    ///
    /// Operand definitions (except those in graph regions) are converted before
    /// this callback is invoked
    ///
    /// `operands_info` provides the current operand values along with their
    /// historical types observed during conversion. The last type in the history
    /// is the most recent type before conversion.
    fn rewrite(
        &mut self,
        ctx: &mut Context,
        rewriter: &mut DialectConversionRewriter,
        op: Ptr<Operation>,
        operands_info: &OperandsInfo,
    ) -> Result<()>;
}

/// What a [ConversionTarget] says about operations of an [OpId] or a dialect.
///
/// See MLIR's [LegalizationAction](https://mlir.llvm.org/doxygen/classmlir_1_1ConversionTarget.html).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegalizationAction {
    /// Always legal.
    Legal,
    /// Legal or illegal as decided by a [DynamicLegalityFn], per operation.
    Dynamic,
    /// Always illegal: conversion must replace the operation.
    Illegal,
}

/// Decides legality of an operation: `Some(true)` legal, `Some(false)` illegal,
/// `None` unknown.
pub type DynamicLegalityFn = Box<dyn Fn(&Context, Ptr<Operation>) -> Option<bool>>;

/// Details of an operation that [ConversionTarget::is_legal] finds legal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LegalOpDetails {
    /// Operations nested in this one are legal too, and are neither converted
    /// nor checked.
    pub is_recursively_legal: bool,
}

/// Which operations are legal after a dialect conversion.
///
/// Legality of an operation is decided by the first of these that applies:
/// 1. the action set for its [OpId];
/// 2. the action set for its dialect;
/// 3. the callback given to [Self::mark_unknown_op_dynamically_legal],
///    as a [LegalizationAction::Dynamic] action.
///
/// When none applies, or a [LegalizationAction::Dynamic] callback returns `None`,
/// legality of the operation is unknown. [apply_full_conversion] rejects every
/// operation that is not legal, and [apply_partial_conversion] rejects only
/// illegal ones.
///
/// Setting a second callback for the same [OpId] or dialect composes the two:
/// the newer callback is asked first, and the older one only when the newer
/// returns `None`.
///
/// See MLIR's [ConversionTarget](https://mlir.llvm.org/docs/DialectConversion/#conversion-target).
#[derive(Default)]
pub struct ConversionTarget {
    ops: HMap<OpId, LegalizationInfo>,
    dialects: HMap<DialectName, LegalizationInfo>,
    unknown_op_legality: Option<DynamicLegalityFn>,
}

impl ConversionTarget {
    /// Create a target with no legal or illegal operations.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set action for operations of `op_id`.
    pub fn set_op_action(&mut self, op_id: OpId, action: LegalizationAction) {
        self.ops.entry(op_id).or_default().action = action;
    }

    /// Mark operations of `op_id` legal as decided by `legality`.
    pub fn set_op_legality(
        &mut self,
        op_id: OpId,
        legality: impl Fn(&Context, Ptr<Operation>) -> Option<bool> + 'static,
    ) {
        self.ops
            .entry(op_id)
            .or_default()
            .set_dynamic(Box::new(legality));
    }

    /// Mark operations of `T` legal.
    pub fn add_legal_op<T: Op>(&mut self) {
        self.set_op_action(T::get_opid_static(), LegalizationAction::Legal);
    }

    /// Mark operations of `T` illegal.
    pub fn add_illegal_op<T: Op>(&mut self) {
        self.set_op_action(T::get_opid_static(), LegalizationAction::Illegal);
    }

    /// Mark operations of `T` legal as decided by `legality`.
    pub fn add_dynamically_legal_op<T: Op>(
        &mut self,
        legality: impl Fn(&Context, Ptr<Operation>) -> Option<bool> + 'static,
    ) {
        self.set_op_legality(T::get_opid_static(), legality);
    }

    /// Set action for operations of `dialect` that have no action of their own.
    pub fn set_dialect_action(&mut self, dialect: DialectName, action: LegalizationAction) {
        self.dialects.entry(dialect).or_default().action = action;
    }

    /// Mark operations of `dialect` that have no action of their own legal.
    pub fn add_legal_dialect(&mut self, dialect: DialectName) {
        self.set_dialect_action(dialect, LegalizationAction::Legal);
    }

    /// Mark operations of `dialect` that have no action of their own illegal.
    pub fn add_illegal_dialect(&mut self, dialect: DialectName) {
        self.set_dialect_action(dialect, LegalizationAction::Illegal);
    }

    /// Mark operations of `dialect` that have no action of their own legal
    /// as decided by `legality`.
    pub fn add_dynamically_legal_dialect(
        &mut self,
        dialect: DialectName,
        legality: impl Fn(&Context, Ptr<Operation>) -> Option<bool> + 'static,
    ) {
        self.dialects
            .entry(dialect)
            .or_default()
            .set_dynamic(Box::new(legality));
    }

    /// Mark operations with no action for their [OpId] or dialect
    /// legal as decided by `legality`.
    pub fn mark_unknown_op_dynamically_legal(
        &mut self,
        legality: impl Fn(&Context, Ptr<Operation>) -> Option<bool> + 'static,
    ) {
        self.unknown_op_legality = Some(compose_legality(
            self.unknown_op_legality.take(),
            Box::new(legality),
        ));
    }

    /// Mark operations nested in a legal operation of `T` legal too.
    ///
    /// `T` must already be marked legal or dynamically legal by its [OpId].
    pub fn mark_op_recursively_legal<T: Op>(&mut self) -> Result<()> {
        self.set_op_recursively_legal(T::get_opid_static(), None)
    }

    /// Mark operations nested in a legal operation of `T` legal too,
    /// when `recursive_legality` returns `Some(true)` or `None` for it.
    ///
    /// `T` must already be marked legal or dynamically legal by its [OpId].
    pub fn mark_op_recursively_legal_if<T: Op>(
        &mut self,
        recursive_legality: impl Fn(&Context, Ptr<Operation>) -> Option<bool> + 'static,
    ) -> Result<()> {
        self.set_op_recursively_legal(T::get_opid_static(), Some(Box::new(recursive_legality)))
    }

    /// Get the action that decides legality of operations of `op_id`, if any.
    pub fn get_op_action(&self, op_id: &OpId) -> Option<LegalizationAction> {
        self.rule(op_id).map(|rule| rule.action)
    }

    /// Get details of `op` if it is legal.
    pub fn is_legal(&self, ctx: &Context, op: Ptr<Operation>) -> Option<LegalOpDetails> {
        let op_id = Operation::get_opid(op, ctx);
        let rule = self.rule(&op_id)?;
        let legal = match rule.action {
            LegalizationAction::Dynamic => rule
                .legality
                .and_then(|legality| legality(ctx, op))
                .unwrap_or(false),
            action => action == LegalizationAction::Legal,
        };
        legal.then(|| LegalOpDetails {
            is_recursively_legal: rule.recursive.is_some_and(|recursive_legality| {
                recursive_legality.is_none_or(|legality| legality(ctx, op).unwrap_or(true))
            }),
        })
    }

    /// Is `op` known to be illegal?
    pub fn is_illegal(&self, ctx: &Context, op: Ptr<Operation>) -> bool {
        let op_id = Operation::get_opid(op, ctx);
        self.rule(&op_id).is_some_and(|rule| match rule.action {
            LegalizationAction::Dynamic => rule
                .legality
                .and_then(|legality| legality(ctx, op))
                .is_some_and(|legal| !legal),
            action => action == LegalizationAction::Illegal,
        })
    }

    fn set_op_recursively_legal(
        &mut self,
        op_id: OpId,
        recursive_legality: Option<DynamicLegalityFn>,
    ) -> Result<()> {
        let Some(info) = self
            .ops
            .get_mut(&op_id)
            .filter(|info| info.action != LegalizationAction::Illegal)
        else {
            return arg_err_noloc!(DialectConversionErr::NotMarkedLegal(op_id.to_string()));
        };
        info.is_recursively_legal = true;
        info.recursive_legality = recursive_legality
            .map(|legality| compose_legality(info.recursive_legality.take(), legality));
        Ok(())
    }

    fn rule(&self, op_id: &OpId) -> Option<LegalityRule<'_>> {
        if let Some(info) = self.ops.get(op_id) {
            return Some(LegalityRule {
                action: info.action,
                legality: info.legality.as_ref(),
                recursive: info
                    .is_recursively_legal
                    .then_some(info.recursive_legality.as_ref()),
            });
        }
        if let Some(info) = self.dialects.get(&op_id.dialect) {
            return Some(LegalityRule {
                action: info.action,
                legality: info.legality.as_ref(),
                recursive: None,
            });
        }
        self.unknown_op_legality
            .as_ref()
            .map(|legality| LegalityRule {
                action: LegalizationAction::Dynamic,
                legality: Some(legality),
                recursive: None,
            })
    }
}

/// How a conversion over a [ConversionTarget] treats operations that are not legal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConversionMode {
    /// Every operation must be legal after conversion: see [apply_full_conversion].
    Full,
    /// No operation may be illegal after conversion: see [apply_partial_conversion].
    Partial,
}

/// Errors from dialect conversion over a [ConversionTarget].
#[derive(Debug, Error)]
pub enum DialectConversionErr {
    /// A full conversion left an operation that is not legal.
    #[error("failed to legalize operation '{0}'")]
    FailedToLegalize(String),
    /// A partial conversion left an illegal operation.
    #[error("failed to legalize operation '{0}' that was explicitly marked illegal")]
    FailedToLegalizeIllegal(String),
    /// Recursive legality was asked for an operation not marked legal by its [OpId].
    #[error("expected operation '{0}' to already be marked as legal")]
    NotMarkedLegal(String),
}

/// Applies dialect conversion rewrites rooted at `op`.
///
/// Conversion is trait-driven and ensures that convertible operand
/// definitions (except those in graph regions) are rewritten before
/// rewriting the current operation.
///
/// All block arguments reachable from `op` are converted up front.
/// Block arguments of blocks inserted during conversion are
/// converted as soon as they're observed via the listener.
//
// ## Algorithm
//
// 1. Collect:
//    - All initially convertible operations
//    - All basic blocks structurally nested under `op`, except under
//      recursively legal operations
// 2. Convert the arguments of every collected block.
// 3. Repeatedly pop from the front; only entries still marked `Queued`
//    are processed.
// 4. For each op, check operand defining ops. If (non-graph region) defs
//    are pending, re-enqueue this op and those defs to the front, so that
//    defs are handled first.
// 5. Actually call the conversion pattern's `rewrite` callback.
// 6. Post rewrite, process recorder events:
//    - mark erased (during this batch) ops and blocks,
//    - update value type-history,
//    - enqueue newly inserted convertible ops and basic blocks,
// 7. Mark rewritten/non-convertible ops as `Processed`.
// 8. Before processing the next op in the queue, convert arguments
//    of newly inserted blocks.
//
// An operation is convertible when [DialectConversion::can_convert_op] accepts
// it and, in a conversion over a [ConversionTarget], the target does not find
// it legal.
pub fn apply_dialect_conversion<C: DialectConversion>(
    ctx: &mut Context,
    conversion: &mut C,
    op: Ptr<Operation>,
) -> Result<IRStatus> {
    let mut driver = Driver::new(conversion, None);
    driver.run(ctx, op)?;
    Ok(driver.rewriter.is_modified().into())
}

/// Applies dialect conversion rewrites rooted at `op`, leaving operations that
/// `target` finds legal unconverted, then fails at the first operation, in
/// pre-order, that `target` does not find legal.
///
/// Operations nested in a recursively legal operation are neither converted
/// nor checked. `op` itself is checked too.
///
/// See MLIR's `applyFullConversion`.
pub fn apply_full_conversion<C: DialectConversion>(
    ctx: &mut Context,
    conversion: &mut C,
    target: &ConversionTarget,
    op: Ptr<Operation>,
) -> Result<IRStatus> {
    apply_conversion(ctx, conversion, target, ConversionMode::Full, op)
}

/// Applies dialect conversion rewrites rooted at `op`, leaving operations that
/// `target` finds legal unconverted, then fails at the first operation, in
/// pre-order, that `target` finds illegal. Operations of unknown legality
/// may remain.
///
/// Operations nested in a recursively legal operation are neither converted
/// nor checked. `op` itself is checked too.
///
/// See MLIR's `applyPartialConversion`.
pub fn apply_partial_conversion<C: DialectConversion>(
    ctx: &mut Context,
    conversion: &mut C,
    target: &ConversionTarget,
    op: Ptr<Operation>,
) -> Result<IRStatus> {
    apply_conversion(ctx, conversion, target, ConversionMode::Partial, op)
}

/// Make [DialectConversion] into a [Pass]
pub struct PassWrapper<C: DialectConversion> {
    name: &'static str,
    conversion: C,
    target: Option<(ConversionTarget, ConversionMode)>,
}

impl<C: DialectConversion> PassWrapper<C> {
    /// Pass running [apply_dialect_conversion].
    pub fn new(name: &'static str, conversion: C) -> Self {
        Self {
            name,
            conversion,
            target: None,
        }
    }

    /// Pass running [apply_full_conversion] or [apply_partial_conversion],
    /// as `mode` says, over `target`.
    pub fn new_with_target(
        name: &'static str,
        conversion: C,
        target: ConversionTarget,
        mode: ConversionMode,
    ) -> Self {
        Self {
            name,
            conversion,
            target: Some((target, mode)),
        }
    }
}

impl<C: DialectConversion> Pass for PassWrapper<C> {
    fn name(&self) -> &'static str {
        self.name
    }

    fn run(
        &mut self,
        op: Ptr<Operation>,
        ctx: &mut Context,
        _analyses: &mut AnalysisManager,
    ) -> Result<PassResult> {
        let mut pass_result = PassResult::default();
        pass_result.ir_changed |= match &self.target {
            None => apply_dialect_conversion(ctx, &mut self.conversion, op)?,
            Some((target, mode)) => apply_conversion(ctx, &mut self.conversion, target, *mode, op)?,
        };
        Ok(pass_result)
    }
}

struct LegalizationInfo {
    action: LegalizationAction,
    legality: Option<DynamicLegalityFn>,
    is_recursively_legal: bool,
    recursive_legality: Option<DynamicLegalityFn>,
}

impl Default for LegalizationInfo {
    fn default() -> Self {
        Self {
            action: LegalizationAction::Illegal,
            legality: None,
            is_recursively_legal: false,
            recursive_legality: None,
        }
    }
}

impl LegalizationInfo {
    fn set_dynamic(&mut self, legality: DynamicLegalityFn) {
        self.action = LegalizationAction::Dynamic;
        self.legality = Some(compose_legality(self.legality.take(), legality));
    }
}

/// The rule [ConversionTarget] applies to an [OpId].
struct LegalityRule<'a> {
    action: LegalizationAction,
    legality: Option<&'a DynamicLegalityFn>,
    /// `Some` when recursively legal, holding the callback that may decide otherwise.
    recursive: Option<Option<&'a DynamicLegalityFn>>,
}

/// Callback asking `newer` first, and `older` only when `newer` returns `None`.
fn compose_legality(
    older: Option<DynamicLegalityFn>,
    newer: DynamicLegalityFn,
) -> DynamicLegalityFn {
    match older {
        None => newer,
        Some(older) => Box::new(move |ctx, op| newer(ctx, op).or_else(|| older(ctx, op))),
    }
}

fn apply_conversion<C: DialectConversion>(
    ctx: &mut Context,
    conversion: &mut C,
    target: &ConversionTarget,
    mode: ConversionMode,
    op: Ptr<Operation>,
) -> Result<IRStatus> {
    let mut driver = Driver::new(conversion, Some(target));
    driver.run(ctx, op)?;
    check_legality(ctx, target, mode, op)?;
    Ok(driver.rewriter.is_modified().into())
}

/// Fail at the first operation under `root`, in pre-order, that `mode` rejects.
fn check_legality(
    ctx: &Context,
    target: &ConversionTarget,
    mode: ConversionMode,
    root: Ptr<Operation>,
) -> Result<()> {
    fn check_op(
        ctx: &Context,
        (target, mode): &mut (&ConversionTarget, ConversionMode),
        node: IRNode,
    ) -> WalkResult<Ptr<Operation>> {
        let IRNode::Operation(op) = node else {
            return walk_advance();
        };
        match target.is_legal(ctx, op) {
            Some(details) if details.is_recursively_legal => walk_skip(),
            Some(_) => walk_advance(),
            None if *mode == ConversionMode::Full || target.is_illegal(ctx, op) => walk_break(op),
            None => walk_advance(),
        }
    }

    let ControlFlow::Break(op) = walk_op(
        ctx,
        &mut (target, mode),
        &WALKCONFIG_PREORDER_FORWARD,
        root,
        check_op,
    ) else {
        return Ok(());
    };
    let op_id = Operation::get_opid(op, ctx).to_string();
    let loc = op.deref(ctx).loc().clone();
    match mode {
        ConversionMode::Full => verify_err!(loc, DialectConversionErr::FailedToLegalize(op_id)),
        ConversionMode::Partial => {
            verify_err!(loc, DialectConversionErr::FailedToLegalizeIllegal(op_id))
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OpState {
    Queued,
    Processed,
    Erased,
}

struct Driver<'a, C: DialectConversion> {
    conversion: &'a mut C,
    target: Option<&'a ConversionTarget>,
    rewriter: DialectConversionRewriter,
    worklist: VecDeque<Ptr<Operation>>,
    pending_block_arg_conversions: Vec<Ptr<BasicBlock>>,
    op_states: HMap<Ptr<Operation>, OpState>,
    previous_types: HMap<Value, Vec<TypeHandle>>,
}

impl<'a, C: DialectConversion> Driver<'a, C> {
    fn new(conversion: &'a mut C, target: Option<&'a ConversionTarget>) -> Self {
        let mut rewriter = DialectConversionRewriter::default();
        rewriter.set_listener(Recorder::default());
        Self {
            conversion,
            target,
            rewriter,
            worklist: VecDeque::new(),
            pending_block_arg_conversions: Vec::new(),
            op_states: HMap::default(),
            previous_types: HMap::default(),
        }
    }

    fn is_erased(&self, op: Ptr<Operation>) -> bool {
        matches!(self.op_states.get(&op), Some(OpState::Erased))
    }

    fn is_processed(&self, op: Ptr<Operation>) -> bool {
        matches!(self.op_states.get(&op), Some(OpState::Processed))
    }

    fn is_queued(&self, op: Ptr<Operation>) -> bool {
        matches!(self.op_states.get(&op), Some(OpState::Queued))
    }

    fn mark_erased(&mut self, op: Ptr<Operation>) {
        self.op_states.insert(op, OpState::Erased);
    }

    fn mark_processed(&mut self, op: Ptr<Operation>) {
        self.op_states.insert(op, OpState::Processed);
    }

    fn mark_enqueued(&mut self, op: Ptr<Operation>) {
        self.op_states.insert(op, OpState::Queued);
    }

    fn enqueue_front(&mut self, op: Ptr<Operation>) {
        assert!(
            !self.is_processed(op) && !self.is_erased(op),
            "Attempted to enqueue an operation that is already terminal-state (processed/erased)"
        );
        self.mark_enqueued(op);
        self.worklist.push_front(op);
    }

    fn enqueue_back(&mut self, op: Ptr<Operation>) {
        assert!(
            !self.is_processed(op) && !self.is_erased(op),
            "Attempted to enqueue an operation that is already terminal-state (processed/erased)"
        );
        self.mark_enqueued(op);
        self.worklist.push_back(op);
    }

    fn op_eligible_for_processing(&self, ctx: &Context, op: Ptr<Operation>) -> bool {
        if self.is_erased(op) || self.is_processed(op) {
            return false;
        }
        self.wants_conversion(ctx, op)
    }

    /// Is `op` a candidate for [DialectConversion::rewrite]?
    /// Operations the target finds legal are not.
    fn wants_conversion(&self, ctx: &Context, op: Ptr<Operation>) -> bool {
        self.target
            .is_none_or(|target| target.is_legal(ctx, op).is_none())
            && self.conversion.can_convert_op(ctx, op)
    }

    fn is_recursively_legal(&self, ctx: &Context, op: Ptr<Operation>) -> bool {
        self.target
            .and_then(|target| target.is_legal(ctx, op))
            .is_some_and(|details| details.is_recursively_legal)
    }

    /// Collects the initial worklist of operations (into `self.worklist`)
    /// and every block structurally nested under `root` (into
    /// `self.pending_block_arg_conversions`), skipping what is nested
    /// in recursively legal operations.
    fn collect_operations_blocks(&mut self, ctx: &mut Context, root: Ptr<Operation>) {
        self.worklist.clear();
        self.pending_block_arg_conversions.clear();
        self.op_states.clear();
        fn walker_callback<C: DialectConversion>(
            ctx: &Context,
            driver: &mut Driver<C>,
            node: IRNode,
        ) -> WalkResult<()> {
            match node {
                IRNode::Operation(op) => {
                    if driver.op_eligible_for_processing(ctx, op) {
                        driver.enqueue_back(op);
                    }
                    if driver.is_recursively_legal(ctx, op) {
                        return walk_skip();
                    }
                }
                IRNode::BasicBlock(block) => driver.pending_block_arg_conversions.push(block),
                IRNode::Region(_) => {}
            }
            walk_advance()
        }
        let _ = walk_op(
            ctx,
            self,
            &WALKCONFIG_PREORDER_FORWARD,
            root,
            walker_callback::<C>,
        );
    }

    fn append_type_history(existing: &mut Vec<TypeHandle>, additional: Vec<TypeHandle>) {
        for ty in additional {
            existing.push_unique(ty);
        }
    }

    fn record_value_replacement(
        &mut self,
        old_value: Value,
        old_type: TypeHandle,
        new_value: Value,
    ) {
        let mut history = self.previous_types.remove(&old_value).unwrap_or_default();
        history.push(old_type);
        let existing = self.previous_types.entry(new_value).or_default();
        Self::append_type_history(existing, history);
    }

    fn record_type_change(&mut self, value: Value, old_type: TypeHandle) {
        let existing = self.previous_types.entry(value).or_default();
        Self::append_type_history(existing, vec![old_type]);
    }

    fn convert_block_argument_type(&mut self, ctx: &mut Context, value: Value) -> Result<()> {
        assert!(matches!(value.defining_entity(), DefiningEntity::Block(_)));

        loop {
            let current_type = value.get_type(ctx);
            if !self.conversion.can_convert_type(ctx, current_type) {
                break;
            }

            let converted_type = self.conversion.convert_type(ctx, current_type)?;
            if converted_type == current_type {
                break;
            }

            self.rewriter.set_value_type(ctx, value, converted_type);
            self.process_recorder_events(ctx)?;
        }

        Ok(())
    }

    fn convert_block_arguments(&mut self, ctx: &mut Context, block: Ptr<BasicBlock>) -> Result<()> {
        log::trace!(
            "Converting block arguments for block: {}",
            block.deref(ctx).unique_name(ctx).disp(ctx)
        );
        let args: Vec<_> = block.deref(ctx).arguments().collect();
        for arg in args {
            self.convert_block_argument_type(ctx, arg)?;
        }
        Ok(())
    }

    fn process_recorder_events(&mut self, ctx: &mut Context) -> Result<()> {
        let events = {
            let listener = self.rewriter.get_listener_mut();
            core::mem::take(&mut listener.events)
        };

        let mut erased_blocks = HSet::default();
        for event in &events {
            match event {
                RecorderEvent::ErasedOperation(op) => self.mark_erased(*op),
                RecorderEvent::ErasedBlock(block) => {
                    erased_blocks.insert(*block);
                }
                _ => {}
            }
        }

        for event in &events {
            match event {
                RecorderEvent::ReplacedValueUses {
                    old_value,
                    old_type,
                    new_value,
                } => {
                    self.record_value_replacement(*old_value, *old_type, *new_value);
                }
                RecorderEvent::ValueTypeChanged {
                    value,
                    old_type,
                    new_type: _,
                } => {
                    self.record_type_change(*value, *old_type);
                }
                RecorderEvent::InsertedOperation(_) => {}
                RecorderEvent::ErasedOperation(_)
                | RecorderEvent::ModifiedOperation(_)
                | RecorderEvent::InsertedBlock(_)
                | RecorderEvent::ErasedBlock(_)
                | RecorderEvent::ErasedRegion(_)
                | RecorderEvent::UnlinkedOperation(_, _)
                | RecorderEvent::UnlinkedBlock(_, _) => {}
            }
        }

        for event in events {
            match event {
                RecorderEvent::InsertedOperation(new_op)
                    if self.op_eligible_for_processing(ctx, new_op) && !self.is_queued(new_op) =>
                {
                    log::trace!(
                        "Inserted operation added to worklist: {}",
                        OpDbg { op: new_op, ctx }
                    );
                    self.enqueue_back(new_op);
                }
                RecorderEvent::InsertedBlock(new_block) if !erased_blocks.contains(&new_block) => {
                    self.pending_block_arg_conversions.push(new_block);
                }
                _ => {}
            }
        }

        Ok(())
    }

    fn process_operation(&mut self, ctx: &mut Context, op: Ptr<Operation>) -> Result<()> {
        log::trace!("Beginning to process operation: {}", OpDbg { op, ctx });

        if !self.wants_conversion(ctx, op) {
            log::trace!(
                "Skipping operation as it is not convertible: {}",
                OpDbg { op, ctx }
            );
            self.mark_processed(op);
            return Ok(());
        }

        let operands: Vec<_> = op.deref(ctx).operands().collect();
        let mut pending_defs = Vec::new();
        for operand in &operands {
            // Block-argument operands should already be converted.
            if let DefiningEntity::Op(def_op) = operand.defining_entity() {
                let def_is_in_graph_region = def_op
                    .deref(ctx)
                    .get_parent_region(ctx)
                    .is_some_and(|region| !region.deref(ctx).has_ssa_dominance(ctx));
                if !def_is_in_graph_region && self.op_eligible_for_processing(ctx, def_op) {
                    pending_defs.push(def_op);
                }
            }
        }

        if !pending_defs.is_empty() {
            // We aren't going to process it now, so add it back to the queue
            // to be processed after its operands' defs are processed.
            self.enqueue_front(op);
            for def_op in pending_defs.into_iter().rev() {
                self.enqueue_front(def_op);
            }
            log::trace!(
                "Operation re-enqueued, to be processed after its operands' defs: {}",
                OpDbg { op, ctx }
            );
            return Ok(());
        }

        let operands: Vec<_> = op.deref(ctx).operands().collect();
        let operands_info = OperandsInfo::new(
            operands
                .into_iter()
                .map(|operand| {
                    (
                        operand,
                        self.previous_types
                            .get(&operand)
                            .cloned()
                            .unwrap_or_default(),
                    )
                })
                .collect(),
        );

        log::trace!("Rewriting operation: {}", OpDbg { op, ctx });
        log::trace!(
            "with the following operands info: {}",
            operands_info.disp(ctx)
        );

        self.rewriter
            .set_insertion_point(OpInsertionPoint::BeforeOperation(op));
        self.conversion
            .rewrite(ctx, &mut self.rewriter, op, &operands_info)?;
        self.process_recorder_events(ctx)?;

        self.mark_processed(op);
        Ok(())
    }

    fn run(&mut self, ctx: &mut Context, root: Ptr<Operation>) -> Result<()> {
        self.collect_operations_blocks(ctx, root);

        // Convert block arguments first
        for block in core::mem::take(&mut self.pending_block_arg_conversions) {
            self.convert_block_arguments(ctx, block)?;
        }

        while let Some(op) = self.worklist.pop_front() {
            // Skip stale duplicate entries and ops that became terminal-state
            // while queued. For the queued case, remove the queue-state first so
            // this op can be re-enqueued if it must be deferred.
            match self.op_states.get(&op).copied() {
                Some(OpState::Queued) => {
                    self.op_states.remove(&op);
                    self.process_operation(ctx, op)?;
                }
                Some(OpState::Processed | OpState::Erased) | None => continue,
            }

            // Convert block arguments for any new blocks added, before processing the next op.
            for block in core::mem::take(&mut self.pending_block_arg_conversions) {
                self.convert_block_arguments(ctx, block)?;
            }
        }
        Ok(())
    }
}
