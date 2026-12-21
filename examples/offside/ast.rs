// SPDX-License-Identifier: Apache-2.0
// Copyright (c) The pliron contributors

//! Abstract syntax tree (AST) types for the Offside language.
//!
//! The language supports:
//!   - Non-negative integer literals
//!   - Arithmetic operators: `+`, `-`, `*`
//!   - Comparison operators: `<`, `>`, `==`, `!=`, `<=`, `>=`
//!   - Variable references
//!   - Function calls: `name(args...)`
//!   - `if cond:\n    stmts\nelse:\n    stmts` — a conditional statement
//!   - `while cond:\n    stmts` — a conditional loop
//!   - `var name` / `var name = expr` — variable declaration statement
//!   - `name = expr` — assignment statement
//!   - `return expr` — return statement
//!   - Function definitions: `def name(params):\n    stmts`

// ANCHOR: ast_bin_op
/// Binary operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    /// Addition `+`
    Add,
    /// Subtraction `-`
    Sub,
    /// Multiplication `*`
    Mul,
    /// Less-than `<`
    Lt,
    /// Greater-than `>`
    Gt,
    /// Less-or-equal `<=`
    Le,
    /// Greater-or-equal `>=`
    Ge,
    /// Equal `==`
    Eq,
    /// Not-equal `!=`
    Ne,
}
// ANCHOR_END: ast_bin_op

// ANCHOR: ast_expr
/// An expression (has a value).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    /// A non-negative integer literal.
    Integer(i64),
    /// A variable reference.
    Variable(String),
    /// A binary operation.
    BinOp {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    /// A function call.
    Call { callee: String, args: Vec<Expr> },
}
// ANCHOR_END: ast_expr

// ANCHOR: ast_stmt
/// A statement (no direct value).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stmt {
    /// Variable declaration: `var name` or `var name = expr`
    VarDecl { name: String, init: Option<Expr> },
    /// Assignment to an existing variable: `name = expr`
    Assign { name: String, value: Expr },
    /// Return statement: `return expr`
    Return(Expr),
    /// While loop: `while cond:` followed by an indented body.
    While { cond: Expr, body: Vec<Stmt> },
    /// Conditional statement: `if cond:` followed by an indented body,
    /// and an optional `else:` block.
    If {
        cond: Expr,
        then_body: Vec<Stmt>,
        else_body: Vec<Stmt>,
    },
    /// An expression used as a statement.
    Expr(Expr),
}
// ANCHOR_END: ast_stmt

// ANCHOR: ast_function
/// A top-level function definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    pub name: String,
    pub params: Vec<String>,
    pub body: Vec<Stmt>,
}
// ANCHOR_END: ast_function

// ---- Pretty printer ------------------------------------------------------

#[allow(dead_code)]
pub fn print_expr(e: &Expr, indent: usize) {
    let pad = "  ".repeat(indent);
    match e {
        Expr::Integer(n) => println!("{pad}Integer({n})"),
        Expr::Variable(v) => println!("{pad}Variable(\"{v}\")"),
        Expr::BinOp { op, lhs, rhs } => {
            println!("{pad}BinOp({op:?})");
            print_expr(lhs, indent + 1);
            print_expr(rhs, indent + 1);
        }
        Expr::Call { callee, args } => {
            println!("{pad}Call(\"{callee}\")");
            for a in args {
                print_expr(a, indent + 1);
            }
        }
    }
}

#[allow(dead_code)]
pub fn print_stmt(s: &Stmt, indent: usize) {
    let pad = "  ".repeat(indent);
    match s {
        Stmt::VarDecl { name, init } => {
            println!("{pad}VarDecl \"{name}\"");
            if let Some(value) = init {
                println!("{pad}  init:");
                print_expr(value, indent + 2);
            }
        }
        Stmt::Assign { name, value } => {
            println!("{pad}Assign \"{name}\" =");
            print_expr(value, indent + 1);
        }
        Stmt::Return(e) => {
            println!("{pad}Return");
            print_expr(e, indent + 1);
        }
        Stmt::While { cond, body } => {
            println!("{pad}While");
            print_expr(cond, indent + 1);
            println!("{pad}  body:");
            for s in body {
                print_stmt(s, indent + 2);
            }
        }
        Stmt::If {
            cond,
            then_body,
            else_body,
        } => {
            println!("{pad}IfStmt");
            print_expr(cond, indent + 1);
            println!("{pad}  then:");
            for s in then_body {
                print_stmt(s, indent + 2);
            }
            println!("{pad}  else:");
            for s in else_body {
                print_stmt(s, indent + 2);
            }
        }
        Stmt::Expr(e) => {
            println!("{pad}ExprStmt");
            print_expr(e, indent + 1);
        }
    }
}

#[allow(dead_code)]
pub fn print_function(f: &Function) {
    print!("Function \"{}\"(", f.name);
    print!("{}", f.params.join(", "));
    println!("):");
    for s in &f.body {
        print_stmt(s, 1);
    }
}
