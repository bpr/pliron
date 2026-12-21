# Chapter 1: Lexing and Parsing Offside

This chapter builds a hand-written frontend for the Offside language:

- An AST module in `examples/offside/ast.rs`,
- A standard Rust `Iterator`-based lexer in `examples/offside/lexer.rs` that
  turns indentation changes into synthetic `Indent` and `Dedent` tokens, and
- A recursive-descent parser with Pratt parsing (precedence climbing) for
  expressions in `examples/offside/parser.rs`.

No external parser-combinator library is used. Everything is plain Rust.

You may skip this chapter if you already have an AST (or know how to build one)
and want to jump straight into `pliron`. The remaining chapters only depend on
the AST types in `examples/offside/ast.rs`.

## Why a hand-written lexer + recursive descent + Pratt parser?

Hand-written parsers are the norm in production compilers (rustc, clang, Mojo,
Go, Python):

1. **Indentation belongs in the lexer.** Counting spaces inside grammar rules
   is messy and error-prone. Instead, the lexer maintains a stack of indentation
   widths and emits synthetic `Indent` and `Dedent` tokens—turning an
   off-side-rule language into a token stream that looks just like `{` and `}`
   to the parser.
2. **Rust's `Iterator` trait is a natural tokenizer interface.** Implementing
   `Iterator<Item = Result<Token, LexError>>` lets the parser wrap the lexer in
   `std::iter::Peekable` with zero framework boilerplate.
3. **Recursive descent shines for statements and blocks**, where each keyword
   (`def`, `if`, `while`, `var`, `return`) maps directly to one readable Rust
   method.
4. **Pratt parsing (or precedence climbing) solves expression precedence.**
   Pure recursive descent needs a separate function for every precedence level
   (`or` -> `and` -> `cmp` -> `bitor` -> `bitxor` -> `bitand` -> `shift` ->
   `add` -> `mul` -> `unary` -> `power` -> `call` -> `primary`). Pratt parsing
   replaces that entire tower with a single loop driven by a `Precedence` table.

## The language

Offside is a simple integer language with Python-style indentation. Every value
is an `i64`.

Example: Fibonacci program in Offside (`examples/offside/fibonacci.off`):

```text
{{#include ../../examples/offside/fibonacci.off}}
```

Example: Factorial program in Offside (`examples/offside/factorial.off`):

```text
{{#include ../../examples/offside/factorial.off}}
```

Supported constructs:

| Construct | Syntax |
|-----------|--------|
| Integer literal | `42` |
| Arithmetic | `+`, `-`, `*` |
| Comparison | `<`, `>`, `==`, `!=`, `<=`, `>=` |
| Variable | `name` |
| Function call | `name(args...)` |
| Parenthesized expression | `(expr)` (may span multiple lines) |
| If statement | `if cond:\n    stmts` with optional `else:\n    stmts` |
| Variable declaration | `var name` or `var name = expr` |
| Assignment | `name = expr` |
| Return | `return expr` |
| While loop | `while cond:\n    stmts` |
| Function definition | `def name(params):\n    stmts` |
| Comments | `# comment to end of line` |

`if` and `while` are **statements**, so neither directly produces a value.

## Grammar

With `NEWLINE`, `INDENT`, and `DEDENT` emitted by the lexer, the grammar is
compact and completely free of whitespace counting:

```text
program  := func_def* EOF
func_def := 'def' IDENT '(' params ')' block
params   := (IDENT (',' IDENT)*)?
block    := ':' NEWLINE INDENT stmt+ DEDENT
stmt     := 'var' IDENT ('=' expr)? NEWLINE
          | 'return' expr NEWLINE
          | 'while' expr block
          | 'if' expr block ('else' block)?
          | IDENT '=' expr NEWLINE
          | expr NEWLINE
expr     := INT
          | IDENT
          | '(' expr ')'
          | expr '(' (expr (',' expr)*)? ')'
          | expr binop expr
binop    := '*' | '+' | '-' | '<' | '>' | '<=' | '>=' | '==' | '!='
```

## The AST

Before writing the lexer or parser, let's look at the tree of Rust types they
produce (defined in `examples/offside/ast.rs`):

### Binary operators and expressions

Expressions always produce an `i64` value:

```rust
{{#include ../../examples/offside/ast.rs:ast_bin_op}}
```

```rust
{{#include ../../examples/offside/ast.rs:ast_expr}}
```

### Statements

Statements do not produce a value. `If` and `While` hold nested statement lists:

```rust
{{#include ../../examples/offside/ast.rs:ast_stmt}}
```

### Functions

A function is a name, a list of parameter names, and a list of body statements:

```rust
{{#include ../../examples/offside/ast.rs:ast_function}}
```

## Part 1: The Off-Side Lexer (`examples/offside/lexer.rs`)

### Tokens

In addition to literals, identifiers, keywords, and operators, the `Token` enum
includes four layout tokens: `Newline`, `Indent`, `Dedent`, and `Eof`.

```rust
{{#include ../../examples/offside/lexer.rs:token_enum}}
```

### The lexer state machine

The `Lexer` wraps a `Peekable<Chars<'a>>` and keeps four small pieces of state:

- `indent_stack`: starts at `[0]`. The top of the stack is always the active
  block's indentation width in spaces.
- `nesting_level`: counts open `(` delimiters. While `nesting_level > 0`,
  newlines and leading spaces are ignored so parenthesized expressions and
  parameter lists can span multiple lines naturally.
- `at_line_start`: `true` at the start of each logical line.
- `pending`: a `VecDeque<Token>` buffer. One source line can close several
  nested blocks at once (producing multiple `Dedent` tokens), and EOF can emit
  a trailing `Newline`, several `Dedent`s, and `Eof` in sequence.

```rust
{{#include ../../examples/offside/lexer.rs:lexer_struct}}
```

### Turning spaces into `Indent` and `Dedent`

Whenever `at_line_start` is true (and we are outside parentheses),
`handle_line_start` counts leading spaces:

1. If the line is blank (`\n`), comment-only (`#...`), or reaches EOF, it is
   ignored without touching `indent_stack`.
2. Otherwise, we compare `indent` against `top = *indent_stack.last()`:
   - **`indent > top`**: push `indent` and enqueue `Token::Indent`.
   - **`indent < top`**: pop levels while `level > indent`, enqueueing one
     `Token::Dedent` per pop. If the stack falls below `indent` without an exact
     match, return `Err(LexError::IndentationError)`.
   - **`indent == top`**: same block, emit nothing.

### Implementing `Iterator`

The entire scanner lives in `impl Iterator for Lexer<'_>`. Notice how it drains
`pending` first, checks `handle_line_start()` at the beginning of a line,
handles EOF by closing any open line and unwinding `indent_stack` back to `[0]`,
and otherwise dispatches on the next character:

```rust
{{#include ../../examples/offside/lexer.rs:lexer_iterator}}
```

Because `Lexer` is a plain Rust `Iterator`, you can test it directly with
`Lexer::new(src).collect::<Result<Vec<_>, _>>()` or feed it into any
iterator adapter.

## Part 2: Recursive Descent + Pratt Parsing (`examples/offside/parser.rs`)

### Precedence levels

Instead of writing separate functions for multiplicative, additive, and
comparison expressions, we define an ordered `Precedence` enum and map each
infix/postfix operator token to its binding power:

```rust
{{#include ../../examples/offside/parser.rs:precedence_enum}}
```

Adding a new operator later (such as `/`, `%`, `and`, `or`, or `**`) only
requires adding a level to `Precedence` and matching the token—the expression
parsing loop itself does not grow.

### The `Parser` struct

`Parser<I>` works over *any* fallible token iterator `I` wrapped in `Peekable`,
providing small helpers (`peek`, `next_token`, `expect`, `expect_ident`,
`peek_precedence`):

```rust
{{#include ../../examples/offside/parser.rs:parser_struct}}
```

### Pratt parsing / precedence climbing for expressions

The core of expression parsing fits in seven lines:

```rust
{{#include ../../examples/offside/parser.rs:pratt_parse_expr}}
```

Here is how it parses `1 + 2 * 3 - 4 == 3`:

1. `parse_expr(Lowest)` calls `parse_prefix()`, reading `1`.
2. Next token is `+` (`Sum > Lowest`), so `parse_infix(1)` consumes `+` and
   recursively calls `parse_expr(Sum)`.
3. Inside `parse_expr(Sum)`:
   - `parse_prefix()` reads `2`.
   - Next token is `*` (`Product > Sum`), so `parse_infix(2)` consumes `*` and
     calls `parse_expr(Product)` -> `3`, returning `2 * 3`.
   - Next token is `-` (`Sum`), and `Sum < Sum` is **false**! The inner loop
     stops and returns `2 * 3`.
4. Back in `parse_expr(Lowest)`, `left` is now `1 + (2 * 3)`. Next token is `-`
   (`Sum > Lowest`), which associates left to build `(1 + (2 * 3)) - 4`.
5. Finally, `==` (`Comparison > Lowest`) wraps the whole left side against `3`,
   producing `((1 + (2 * 3)) - 4) == 3`.

Notice that passing `prec` directly to the recursive `parse_expr(prec)` gives
**left-associativity** (`a - b - c` parses as `(a - b) - c`). If you ever add a
right-associative operator like `**`, passing a slightly lower binding power
makes it associate right.

`parse_prefix` handles atoms (integers, variables, and parenthesized
expressions):

```rust
{{#include ../../examples/offside/parser.rs:pratt_parse_prefix}}
```

`parse_infix` handles both binary operators and function calls (`LParen` at
`Precedence::Call`):

```rust
{{#include ../../examples/offside/parser.rs:pratt_parse_infix}}
```

### Recursive descent for blocks, statements, and functions

Because the lexer turned indentation into `Indent` and `Dedent`, parsing an
indented block is literally matching `:`, `Newline`, `Indent`, a loop of
statements, and `Dedent`:

```rust
{{#include ../../examples/offside/parser.rs:parse_block}}
```

Control-flow statements become tiny, readable recursive-descent methods that
reuse `parse_block`:

```rust
{{#include ../../examples/offside/parser.rs:parse_while_stmt}}
```

```rust
{{#include ../../examples/offside/parser.rs:parse_if_stmt}}
```

`parse_stmt` dispatches on the leading keyword. For anything else, it parses an
expression and checks whether `=` follows—cleanly distinguishing assignments
(`x = expr`) from expression statements (`foo(x)`) using only one token of
lookahead:

```rust
{{#include ../../examples/offside/parser.rs:parse_stmt}}
```

Top-level function definitions and the public `parse_program` entry point tie
everything together:

```rust
{{#include ../../examples/offside/parser.rs:parse_func_def}}
```

```rust
{{#include ../../examples/offside/parser.rs:parse_program}}
```

## Try it out

Run the lexer and parser tests to see the token streams and parsed ASTs:

```sh
cargo test --example offside -- lex_indent_and_dedent --show-output
cargo test --example offside -- test_pratt_precedence_and_associativity --show-output
cargo test --example offside -- test_ast_fibonacci --show-output
cargo test --example offside -- test_ast_factorial --show-output
```

*Exercise*: Try adding unary negation (`-x`) by adding a `Precedence::Prefix`
variant and handling `Token::Minus` inside `parse_prefix`.

## Next step

Chapter 2 defines the Offside dialect operation set in a reusable module and
demonstrates constructing those ops by hand.
