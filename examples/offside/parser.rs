// SPDX-License-Identifier: Apache-2.0
// Copyright (c) The pliron contributors

//! Hand-written recursive-descent parser with Pratt / precedence-climbing
//! expression parsing for the Offside language.
//!
//! Statements, blocks (`:` + `Newline` + `Indent` ... `Dedent`), and function
//! definitions use straightforward recursive descent. Expressions use a single
//! precedence-driven loop so adding operator precedence levels does not require
//! a tower of mutually recursive grammar functions.

use std::{fmt, iter::Peekable};

use crate::{
    ast::{BinOp, Expr, Function, Stmt},
    lexer::{LexError, Lexer, Token},
};

/// Errors produced while parsing an Offside program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    Lex(LexError),
    UnexpectedToken { expected: String, found: Token },
    UnexpectedEof { expected: String },
    InvalidAssignmentTarget,
    InvalidCallTarget,
}

impl From<LexError> for ParseError {
    fn from(err: LexError) -> Self {
        ParseError::Lex(err)
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::Lex(e) => write!(f, "lex error: {e}"),
            ParseError::UnexpectedToken { expected, found } => {
                write!(f, "expected {expected}, found {found:?}")
            }
            ParseError::UnexpectedEof { expected } => {
                write!(f, "expected {expected}, found end of input")
            }
            ParseError::InvalidAssignmentTarget => {
                write!(f, "left-hand side of assignment must be a variable name")
            }
            ParseError::InvalidCallTarget => {
                write!(f, "call target must be a function name")
            }
        }
    }
}

impl std::error::Error for ParseError {}

// ANCHOR: precedence_enum
/// Operator binding powers ordered from lowest to highest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Precedence {
    Lowest,
    Comparison, // == != < > <= >=
    Sum,        // + -
    Product,    // *
    Call,       // callee(args...)
}

/// Map an infix/postfix token to its precedence level.
fn token_precedence(tok: &Token) -> Precedence {
    match tok {
        Token::Eq | Token::Ne | Token::Lt | Token::Gt | Token::Le | Token::Ge => {
            Precedence::Comparison
        }
        Token::Plus | Token::Minus => Precedence::Sum,
        Token::Star => Precedence::Product,
        Token::LParen => Precedence::Call,
        _ => Precedence::Lowest,
    }
}
// ANCHOR_END: precedence_enum

// ANCHOR: parser_struct
/// Recursive-descent + Pratt parser consuming any fallible [`Token`] iterator.
pub struct Parser<I: Iterator<Item = Result<Token, LexError>>> {
    tokens: Peekable<I>,
}

impl<I: Iterator<Item = Result<Token, LexError>>> Parser<I> {
    pub fn new(tokens: I) -> Self {
        Self {
            tokens: tokens.peekable(),
        }
    }

    /// Peek at the next token without consuming it, propagating any lexer error.
    fn peek(&mut self) -> Result<Option<&Token>, ParseError> {
        match self.tokens.peek() {
            Some(Ok(tok)) => Ok(Some(tok)),
            Some(Err(err)) => Err(ParseError::Lex(err.clone())),
            None => Ok(None),
        }
    }

    /// Consume and return the next token.
    fn next_token(&mut self) -> Result<Token, ParseError> {
        match self.tokens.next() {
            Some(Ok(tok)) => Ok(tok),
            Some(Err(err)) => Err(ParseError::Lex(err)),
            None => Ok(Token::Eof),
        }
    }

    /// Consume the next token and verify it equals `expected`.
    fn expect(&mut self, expected: &Token) -> Result<(), ParseError> {
        let tok = self.next_token()?;
        if &tok == expected {
            Ok(())
        } else {
            Err(ParseError::UnexpectedToken {
                expected: format!("{expected:?}"),
                found: tok,
            })
        }
    }

    /// Consume an identifier token and return its name.
    fn expect_ident(&mut self) -> Result<String, ParseError> {
        match self.next_token()? {
            Token::Ident(name) => Ok(name),
            Token::Eof => Err(ParseError::UnexpectedEof {
                expected: "identifier".into(),
            }),
            found => Err(ParseError::UnexpectedToken {
                expected: "identifier".into(),
                found,
            }),
        }
    }

    /// Look up the binding power of the upcoming token.
    fn peek_precedence(&mut self) -> Result<Precedence, ParseError> {
        Ok(self.peek()?.map_or(Precedence::Lowest, token_precedence))
    }
    // ANCHOR_END: parser_struct

    // ---- Pratt / precedence-climbing expression parser -------------------

    // ANCHOR: pratt_parse_expr
    /// Parse an expression whose operators all bind tighter than `min_prec`.
    fn parse_expr(&mut self, min_prec: Precedence) -> Result<Expr, ParseError> {
        let mut left = self.parse_prefix()?;

        while min_prec < self.peek_precedence()? {
            left = self.parse_infix(left)?;
        }

        Ok(left)
    }
    // ANCHOR_END: pratt_parse_expr

    // ANCHOR: pratt_parse_prefix
    /// Parse a prefix (nud) expression: literal, identifier, or `(expr)`.
    fn parse_prefix(&mut self) -> Result<Expr, ParseError> {
        match self.next_token()? {
            Token::Int(n) => Ok(Expr::Integer(n)),
            Token::Ident(name) => Ok(Expr::Variable(name)),
            Token::LParen => {
                let expr = self.parse_expr(Precedence::Lowest)?;
                self.expect(&Token::RParen)?;
                Ok(expr)
            }
            Token::Eof => Err(ParseError::UnexpectedEof {
                expected: "expression".into(),
            }),
            found => Err(ParseError::UnexpectedToken {
                expected: "expression".into(),
                found,
            }),
        }
    }
    // ANCHOR_END: pratt_parse_prefix

    // ANCHOR: pratt_parse_infix
    /// Parse an infix/postfix (led) continuation given an already-parsed `left`.
    fn parse_infix(&mut self, left: Expr) -> Result<Expr, ParseError> {
        let tok = self.next_token()?;

        // Function call: `callee(arg1, arg2, ...)`
        if tok == Token::LParen {
            let Expr::Variable(callee) = left else {
                return Err(ParseError::InvalidCallTarget);
            };
            let args = self.parse_call_args()?;
            return Ok(Expr::Call { callee, args });
        }

        let prec = token_precedence(&tok);
        let op = match tok {
            Token::Plus => BinOp::Add,
            Token::Minus => BinOp::Sub,
            Token::Star => BinOp::Mul,
            Token::Lt => BinOp::Lt,
            Token::Gt => BinOp::Gt,
            Token::Le => BinOp::Le,
            Token::Ge => BinOp::Ge,
            Token::Eq => BinOp::Eq,
            Token::Ne => BinOp::Ne,
            found => {
                return Err(ParseError::UnexpectedToken {
                    expected: "binary operator".into(),
                    found,
                });
            }
        };

        // Pass `prec` directly for left-associative operators: another operator
        // of the same precedence will stop the inner loop and associate left.
        let right = self.parse_expr(prec)?;
        Ok(Expr::BinOp {
            op,
            lhs: Box::new(left),
            rhs: Box::new(right),
        })
    }
    // ANCHOR_END: pratt_parse_infix

    /// Parse comma-separated call arguments up to the closing `)`.
    fn parse_call_args(&mut self) -> Result<Vec<Expr>, ParseError> {
        let mut args = Vec::new();
        if self.peek()? == Some(&Token::RParen) {
            self.next_token()?;
            return Ok(args);
        }
        loop {
            args.push(self.parse_expr(Precedence::Lowest)?);
            match self.peek()? {
                Some(Token::Comma) => {
                    self.next_token()?;
                }
                Some(Token::RParen) => {
                    self.next_token()?;
                    break;
                }
                Some(_) => {
                    let found = self.next_token()?;
                    return Err(ParseError::UnexpectedToken {
                        expected: "',' or ')'".into(),
                        found,
                    });
                }
                None => {
                    return Err(ParseError::UnexpectedEof {
                        expected: "',' or ')'".into(),
                    });
                }
            }
        }
        Ok(args)
    }

    // ---- Recursive-descent statement and block parsers -------------------

    // ANCHOR: parse_block
    /// Parse an indented block: `':' NEWLINE INDENT stmt+ DEDENT`.
    fn parse_block(&mut self) -> Result<Vec<Stmt>, ParseError> {
        self.expect(&Token::Colon)?;
        self.expect(&Token::Newline)?;
        self.expect(&Token::Indent)?;

        let mut stmts = Vec::new();
        while !matches!(self.peek()?, Some(Token::Dedent | Token::Eof) | None) {
            if self.peek()? == Some(&Token::Newline) {
                self.next_token()?;
                continue;
            }
            stmts.push(self.parse_stmt()?);
        }

        self.expect(&Token::Dedent)?;
        Ok(stmts)
    }
    // ANCHOR_END: parse_block

    /// Parse a variable declaration: `var name` or `var name = expr`.
    fn parse_var_decl(&mut self) -> Result<Stmt, ParseError> {
        self.expect(&Token::Var)?;
        let name = self.expect_ident()?;
        let init = if self.peek()? == Some(&Token::Assign) {
            self.next_token()?;
            Some(self.parse_expr(Precedence::Lowest)?)
        } else {
            None
        };
        self.expect(&Token::Newline)?;
        Ok(Stmt::VarDecl { name, init })
    }

    /// Parse a return statement: `return expr`.
    fn parse_return_stmt(&mut self) -> Result<Stmt, ParseError> {
        self.expect(&Token::Return)?;
        let value = self.parse_expr(Precedence::Lowest)?;
        self.expect(&Token::Newline)?;
        Ok(Stmt::Return(value))
    }

    // ANCHOR: parse_while_stmt
    /// Parse a while loop: `while cond: <indented block>`.
    fn parse_while_stmt(&mut self) -> Result<Stmt, ParseError> {
        self.expect(&Token::While)?;
        let cond = self.parse_expr(Precedence::Lowest)?;
        let body = self.parse_block()?;
        Ok(Stmt::While { cond, body })
    }
    // ANCHOR_END: parse_while_stmt

    // ANCHOR: parse_if_stmt
    /// Parse an if statement: `if cond: <block>` with an optional `else: <block>`.
    fn parse_if_stmt(&mut self) -> Result<Stmt, ParseError> {
        self.expect(&Token::If)?;
        let cond = self.parse_expr(Precedence::Lowest)?;
        let then_body = self.parse_block()?;
        let else_body = if self.peek()? == Some(&Token::Else) {
            self.next_token()?;
            self.parse_block()?
        } else {
            Vec::new()
        };
        Ok(Stmt::If {
            cond,
            then_body,
            else_body,
        })
    }
    // ANCHOR_END: parse_if_stmt

    // ANCHOR: parse_stmt
    /// Parse any statement.
    fn parse_stmt(&mut self) -> Result<Stmt, ParseError> {
        match self.peek()? {
            Some(Token::Var) => self.parse_var_decl(),
            Some(Token::Return) => self.parse_return_stmt(),
            Some(Token::While) => self.parse_while_stmt(),
            Some(Token::If) => self.parse_if_stmt(),
            _ => {
                let expr = self.parse_expr(Precedence::Lowest)?;
                if self.peek()? == Some(&Token::Assign) {
                    self.next_token()?;
                    let Expr::Variable(name) = expr else {
                        return Err(ParseError::InvalidAssignmentTarget);
                    };
                    let value = self.parse_expr(Precedence::Lowest)?;
                    self.expect(&Token::Newline)?;
                    Ok(Stmt::Assign { name, value })
                } else {
                    self.expect(&Token::Newline)?;
                    Ok(Stmt::Expr(expr))
                }
            }
        }
    }
    // ANCHOR_END: parse_stmt

    // ---- Top-level parsers -----------------------------------------------

    /// Parse comma-separated parameter names inside `(...)`.
    fn parse_params(&mut self) -> Result<Vec<String>, ParseError> {
        self.expect(&Token::LParen)?;
        let mut params = Vec::new();
        if self.peek()? == Some(&Token::RParen) {
            self.next_token()?;
            return Ok(params);
        }
        loop {
            params.push(self.expect_ident()?);
            match self.peek()? {
                Some(Token::Comma) => {
                    self.next_token()?;
                }
                Some(Token::RParen) => {
                    self.next_token()?;
                    break;
                }
                Some(_) => {
                    let found = self.next_token()?;
                    return Err(ParseError::UnexpectedToken {
                        expected: "',' or ')'".into(),
                        found,
                    });
                }
                None => {
                    return Err(ParseError::UnexpectedEof {
                        expected: "',' or ')'".into(),
                    });
                }
            }
        }
        Ok(params)
    }

    // ANCHOR: parse_func_def
    /// Parse a function definition: `def name(params): <indented block>`.
    fn parse_func_def(&mut self) -> Result<Function, ParseError> {
        self.expect(&Token::Def)?;
        let name = self.expect_ident()?;
        let params = self.parse_params()?;
        let body = self.parse_block()?;
        Ok(Function { name, params, body })
    }
    // ANCHOR_END: parse_func_def

    /// Parse a complete program: zero or more function definitions until EOF.
    pub fn parse_functions(&mut self) -> Result<Vec<Function>, ParseError> {
        let mut funcs = Vec::new();
        while !matches!(self.peek()?, Some(Token::Eof) | None) {
            if self.peek()? == Some(&Token::Newline) {
                self.next_token()?;
                continue;
            }
            funcs.push(self.parse_func_def()?);
        }
        Ok(funcs)
    }
}

// ANCHOR: parse_program
/// Lex and parse an Offside source string into a list of top-level functions.
pub fn parse_program(src: &str) -> Result<Vec<Function>, String> {
    let mut parser = Parser::new(Lexer::new(src));
    parser.parse_functions().map_err(|err| err.to_string())
}
// ANCHOR_END: parse_program

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::print_function;

    #[test]
    fn test_ast_fibonacci() {
        let file_name = "examples/offside/fibonacci.off";
        let src = std::fs::read_to_string(file_name).expect("failed to read source file");
        let funcs = parse_program(&src).expect("fibonacci.off should parse");
        assert_eq!(funcs.len(), 2);
        for f in &funcs {
            print_function(f);
        }
    }

    #[test]
    fn test_ast_factorial() {
        let file_name = "examples/offside/factorial.off";
        let src = std::fs::read_to_string(file_name).expect("failed to read source file");
        let funcs = parse_program(&src).expect("factorial.off should parse");
        assert_eq!(funcs.len(), 2);
        for f in &funcs {
            print_function(f);
        }
    }

    #[test]
    fn test_pratt_precedence_and_associativity() {
        let src = "\
def main():
    return 1 + 2 * 3 - 4 == 3
";
        let funcs = parse_program(src).expect("expression should parse");
        let Stmt::Return(expr) = &funcs[0].body[0] else {
            panic!("expected return statement");
        };
        // Expect: ((1 + (2 * 3)) - 4) == 3
        let expected = Expr::BinOp {
            op: BinOp::Eq,
            lhs: Box::new(Expr::BinOp {
                op: BinOp::Sub,
                lhs: Box::new(Expr::BinOp {
                    op: BinOp::Add,
                    lhs: Box::new(Expr::Integer(1)),
                    rhs: Box::new(Expr::BinOp {
                        op: BinOp::Mul,
                        lhs: Box::new(Expr::Integer(2)),
                        rhs: Box::new(Expr::Integer(3)),
                    }),
                }),
                rhs: Box::new(Expr::Integer(4)),
            }),
            rhs: Box::new(Expr::Integer(3)),
        };
        assert_eq!(expr, &expected);
    }
}
