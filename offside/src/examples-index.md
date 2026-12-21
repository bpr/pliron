# Examples Index

This index maps tutorial chapters to runnable examples.

## Chapter mapping

| Chapter | Focus | Tests |
|---|---|---|
| Chapter 1 | Off-side lexer and recursive-descent + Pratt parser | `lexer::tests::lex_indent_and_dedent`<br>`lexer::tests::lex_ignores_blank_lines_comments_and_paren_newlines`<br>`lexer::tests::lex_bad_dedent_is_error`<br>`parser::tests::test_pratt_precedence_and_associativity`<br>`parser::tests::test_ast_fibonacci`<br>`parser::tests::test_ast_factorial` |
| Chapter 2 | Dialect definitions and manual IR construction | `dialect::tests::build_fib_example` |
| Chapter 3 | AST to Offside dialect lowering | `from_ast::tests::fibonacci_from_ast`<br>`from_ast::tests::factorial_from_ast`<br>`from_ast::tests::inline_fibonacci_from_ast` |
| Chapter 4 | Offside dialect to LLVM dialect lowering | `to_llvm::tests::fibonacci_to_llvm`<br>`to_llvm::tests::factorial_to_llvm`<br>`to_llvm::tests::inline_fibonacci_to_llvm`<br>`to_llvm::tests::if_else_to_llvm` |
| Chapter 5 | JIT execution | `jit::tests::fibonacci_jit`<br>`jit::tests::factorial_jit`<br>`jit::tests::if_else_jit` |

## Running chapter tests

```sh
cargo test --example offside -- --list
cargo test --example offside -- --show-output
```

Run a single test by name:

```sh
cargo test --example offside -- fibonacci_to_llvm --show-output
```

Run the end-to-end CLI example:

```sh
cargo run --example offside -- --input examples/offside/fibonacci.off --fn main --arg 5
```

## Testing strategy

As examples become implementation-heavy, mirror key behaviors in integration tests under `tests/` so chapter claims remain verifiable in CI.

## Suggested learning paths

- Parser-focused: Start at Chapter 1.
- IR design-focused: Start at Chapter 2, then Chapter 3 and Chapter 4.
- End-to-end pipeline: All chapters, in order.
