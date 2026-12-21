// SPDX-License-Identifier: Apache-2.0
// Copyright (c) The pliron contributors

//! Off-side rule lexer implemented as a standard Rust [`Iterator`].
//!
//! Instead of making the parser count spaces, the lexer tracks indentation
//! levels with a stack and emits synthetic [`Token::Indent`] and
//! [`Token::Dedent`] tokens (along with [`Token::Newline`] at the end of
//! logical lines). To the parser, `Indent` and `Dedent` behave just like
//! `{` and `}` in a brace-delimited language.

use std::{cmp::Ordering, collections::VecDeque, fmt, iter::Peekable, str::Chars};

// ANCHOR: token_enum
/// Tokens produced by the Offside lexer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    // Literals and identifiers
    Int(i64),
    Ident(String),

    // Keywords
    Def,
    Var,
    If,
    Else,
    While,
    Return,

    // Operators and punctuation
    LParen, // (
    RParen, // )
    Comma,  // ,
    Colon,  // :
    Assign, // =
    Eq,     // ==
    Ne,     // !=
    Lt,     // <
    Gt,     // >
    Le,     // <=
    Ge,     // >=
    Plus,   // +
    Minus,  // -
    Star,   // *

    // Layout (off-side rule)
    Newline,
    Indent,
    Dedent,
    Eof,
}
// ANCHOR_END: token_enum

/// Errors raised while tokenizing Offside source text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LexError {
    UnexpectedChar(char),
    InvalidInteger(String),
    IndentationError,
    TabInIndentation,
    UnexpectedEof,
}

impl fmt::Display for LexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LexError::UnexpectedChar(c) => write!(f, "unexpected character '{c}'"),
            LexError::InvalidInteger(s) => write!(f, "invalid integer literal '{s}'"),
            LexError::IndentationError => write!(f, "inconsistent indentation"),
            LexError::TabInIndentation => write!(f, "tabs are not allowed in indentation"),
            LexError::UnexpectedEof => write!(f, "unexpected end of file inside parentheses"),
        }
    }
}

impl std::error::Error for LexError {}

// ANCHOR: lexer_struct
/// Iterator-based tokenizer that implements the Python-style off-side rule.
pub struct Lexer<'a> {
    chars: Peekable<Chars<'a>>,
    /// Stack of active indentation widths, always starting with `[0]`.
    indent_stack: Vec<usize>,
    /// Parenthesis nesting depth; while `> 0`, newlines and indentation are ignored.
    nesting_level: usize,
    /// True when the next non-blank line's leading spaces determine indentation.
    at_line_start: bool,
    /// Pending tokens buffered when one input event emits multiple tokens
    /// (e.g., closing several nested blocks at once).
    pending: VecDeque<Token>,
    /// True once `Token::Eof` has been queued.
    eof_emitted: bool,
}

impl<'a> Lexer<'a> {
    pub fn new(source: &'a str) -> Self {
        Self {
            chars: source.chars().peekable(),
            indent_stack: vec![0],
            nesting_level: 0,
            at_line_start: true,
            pending: VecDeque::new(),
            eof_emitted: false,
        }
    }

    /// Consume everything up to (but not including) the next `\n` or EOF.
    fn skip_comment(&mut self) {
        while let Some(&c) = self.chars.peek() {
            if c == '\n' {
                break;
            }
            self.chars.next();
        }
    }

    // ANCHOR: lexer_indent
    /// Measure indentation at the start of a logical line, skipping blank and
    /// comment-only lines, and enqueue any resulting `Indent` / `Dedent` tokens.
    fn handle_line_start(&mut self) -> Result<(), LexError> {
        loop {
            let mut indent = 0;
            while let Some(&c) = self.chars.peek() {
                match c {
                    ' ' => {
                        self.chars.next();
                        indent += 1;
                    }
                    '\t' => return Err(LexError::TabInIndentation),
                    '\r' => {
                        self.chars.next();
                    }
                    _ => break,
                }
            }

            // Blank lines, comment-only lines, and trailing whitespace before EOF
            // do not affect the indentation stack.
            match self.chars.peek() {
                Some('\n') => {
                    self.chars.next();
                    continue;
                }
                Some('#') => {
                    self.skip_comment();
                    if self.chars.peek() == Some(&'\n') {
                        self.chars.next();
                    }
                    continue;
                }
                None => return Ok(()),
                Some(_) => {
                    self.at_line_start = false;
                    let top = *self.indent_stack.last().expect("indent stack is non-empty");
                    match indent.cmp(&top) {
                        Ordering::Greater => {
                            self.indent_stack.push(indent);
                            self.pending.push_back(Token::Indent);
                        }
                        Ordering::Less => {
                            while let Some(&level) = self.indent_stack.last() {
                                match level.cmp(&indent) {
                                    Ordering::Greater => {
                                        self.indent_stack.pop();
                                        self.pending.push_back(Token::Dedent);
                                    }
                                    Ordering::Equal => break,
                                    Ordering::Less => return Err(LexError::IndentationError),
                                }
                            }
                        }
                        Ordering::Equal => {}
                    }
                    return Ok(());
                }
            }
        }
    }
    // ANCHOR_END: lexer_indent
}
// ANCHOR_END: lexer_struct

// ANCHOR: lexer_iterator
impl Iterator for Lexer<'_> {
    type Item = Result<Token, LexError>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(tok) = self.pending.pop_front() {
                return Some(Ok(tok));
            }
            if self.eof_emitted {
                return None;
            }

            // Measure indentation at the start of each logical line (outside parens).
            if self.at_line_start && self.nesting_level == 0 {
                if let Err(err) = self.handle_line_start() {
                    return Some(Err(err));
                }
                if !self.pending.is_empty() {
                    continue;
                }
            }

            let Some(&c) = self.chars.peek() else {
                // End of input: close any open line and unwind all open blocks.
                self.eof_emitted = true;
                if self.nesting_level > 0 {
                    return Some(Err(LexError::UnexpectedEof));
                }
                if !self.at_line_start {
                    self.pending.push_back(Token::Newline);
                }
                while self.indent_stack.len() > 1 {
                    self.indent_stack.pop();
                    self.pending.push_back(Token::Dedent);
                }
                self.pending.push_back(Token::Eof);
                continue;
            };

            match c {
                ' ' | '\t' | '\r' => {
                    self.chars.next();
                }
                '#' => {
                    self.skip_comment();
                }
                '\\' => {
                    // Explicit line continuation: `\` followed by a newline joins lines.
                    self.chars.next();
                    if self.chars.peek() == Some(&'\r') {
                        self.chars.next();
                    }
                    if self.chars.peek() == Some(&'\n') {
                        self.chars.next();
                    } else {
                        return Some(Err(LexError::UnexpectedChar('\\')));
                    }
                }
                '\n' => {
                    self.chars.next();
                    if self.nesting_level == 0 {
                        self.at_line_start = true;
                        return Some(Ok(Token::Newline));
                    }
                }
                '(' => {
                    self.chars.next();
                    self.nesting_level += 1;
                    return Some(Ok(Token::LParen));
                }
                ')' => {
                    self.chars.next();
                    self.nesting_level = self.nesting_level.saturating_sub(1);
                    return Some(Ok(Token::RParen));
                }
                ',' => {
                    self.chars.next();
                    return Some(Ok(Token::Comma));
                }
                ':' => {
                    self.chars.next();
                    return Some(Ok(Token::Colon));
                }
                '+' => {
                    self.chars.next();
                    return Some(Ok(Token::Plus));
                }
                '-' => {
                    self.chars.next();
                    return Some(Ok(Token::Minus));
                }
                '*' => {
                    self.chars.next();
                    return Some(Ok(Token::Star));
                }
                '=' => {
                    self.chars.next();
                    if self.chars.peek() == Some(&'=') {
                        self.chars.next();
                        return Some(Ok(Token::Eq));
                    }
                    return Some(Ok(Token::Assign));
                }
                '!' => {
                    self.chars.next();
                    if self.chars.peek() == Some(&'=') {
                        self.chars.next();
                        return Some(Ok(Token::Ne));
                    }
                    return Some(Err(LexError::UnexpectedChar('!')));
                }
                '<' => {
                    self.chars.next();
                    if self.chars.peek() == Some(&'=') {
                        self.chars.next();
                        return Some(Ok(Token::Le));
                    }
                    return Some(Ok(Token::Lt));
                }
                '>' => {
                    self.chars.next();
                    if self.chars.peek() == Some(&'=') {
                        self.chars.next();
                        return Some(Ok(Token::Ge));
                    }
                    return Some(Ok(Token::Gt));
                }
                'a'..='z' | 'A'..='Z' | '_' => {
                    let mut ident = String::new();
                    while let Some(&ch) = self.chars.peek() {
                        if ch.is_ascii_alphanumeric() || ch == '_' {
                            ident.push(ch);
                            self.chars.next();
                        } else {
                            break;
                        }
                    }
                    let tok = match ident.as_str() {
                        "def" => Token::Def,
                        "var" => Token::Var,
                        "if" => Token::If,
                        "else" => Token::Else,
                        "while" => Token::While,
                        "return" => Token::Return,
                        _ => Token::Ident(ident),
                    };
                    return Some(Ok(tok));
                }
                '0'..='9' => {
                    let mut digits = String::new();
                    while let Some(&ch) = self.chars.peek() {
                        if ch.is_ascii_digit() {
                            digits.push(ch);
                            self.chars.next();
                        } else {
                            break;
                        }
                    }
                    return match digits.parse::<i64>() {
                        Ok(n) => Some(Ok(Token::Int(n))),
                        Err(_) => Some(Err(LexError::InvalidInteger(digits))),
                    };
                }
                _ => {
                    let bad = self.chars.next().unwrap();
                    return Some(Err(LexError::UnexpectedChar(bad)));
                }
            }
        }
    }
}
// ANCHOR_END: lexer_iterator

#[cfg(test)]
mod tests {
    use super::*;

    fn lex_all(src: &str) -> Result<Vec<Token>, LexError> {
        Lexer::new(src).collect()
    }

    #[test]
    fn lex_indent_and_dedent() {
        let src = "\
def f(x):
    if x < 2:
        return x
    return 0
";
        let tokens = lex_all(src).expect("lexing should succeed");
        assert_eq!(
            tokens,
            vec![
                Token::Def,
                Token::Ident("f".into()),
                Token::LParen,
                Token::Ident("x".into()),
                Token::RParen,
                Token::Colon,
                Token::Newline,
                Token::Indent,
                Token::If,
                Token::Ident("x".into()),
                Token::Lt,
                Token::Int(2),
                Token::Colon,
                Token::Newline,
                Token::Indent,
                Token::Return,
                Token::Ident("x".into()),
                Token::Newline,
                Token::Dedent,
                Token::Return,
                Token::Int(0),
                Token::Newline,
                Token::Dedent,
                Token::Eof,
            ]
        );
    }

    #[test]
    fn lex_ignores_blank_lines_comments_and_paren_newlines() {
        let src = "\
# leading comment

def add(
    a,
    b
):
    # inside block
    return (a +
        b)
";
        let tokens = lex_all(src).expect("lexing should succeed");
        assert_eq!(
            tokens,
            vec![
                Token::Def,
                Token::Ident("add".into()),
                Token::LParen,
                Token::Ident("a".into()),
                Token::Comma,
                Token::Ident("b".into()),
                Token::RParen,
                Token::Colon,
                Token::Newline,
                Token::Indent,
                Token::Return,
                Token::LParen,
                Token::Ident("a".into()),
                Token::Plus,
                Token::Ident("b".into()),
                Token::RParen,
                Token::Newline,
                Token::Dedent,
                Token::Eof,
            ]
        );
    }

    #[test]
    fn lex_bad_dedent_is_error() {
        let src = "\
def f(x):
    var a = 1
  return a
";
        assert_eq!(lex_all(src), Err(LexError::IndentationError));
    }
}
