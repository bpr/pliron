# Offside Tutorial

This tutorial teaches pliron by building a small indentation-sensitive
(Python-like) language called **Offside** and a complete compiler pipeline for it.

Unlike the sibling Kaleidoscope tutorial (which uses curly braces and the
`combine` parser combinator library), Offside uses Python's **off-side rule**
for block structure, a standard Rust `Iterator`-based tokenizer that emits
`Indent` and `Dedent` tokens, and a hand-written **recursive-descent** parser
with **Pratt parsing / precedence climbing** for expressions.

The tutorial takes you through the following chapters:

1. Lex and parse Offside source text into an AST.
2. Define a new Offside dialect for the language.
3. Lower AST nodes into the Offside dialect IR.
4. Lower the Offside dialect into LLVM dialect IR.
5. Use LLVM-JIT to compile and run the resulting LLVM IR.

## Prerequisites

- Comfortable with Rust (did you read the Rust book?).
- Familiarity with basic compiler terms (lexer, AST, IR, lowering).

## How to use this tutorial

1. Read a chapter.
2. Try out the example tests.
3. Modify it (as desired) or add new tests and re-run.
4. Move to the next chapter.

Each chapter mentions runnable example tests that you can execute.
Typically, you can run them with:

```sh
cargo test --example offside -- <test_name> --show-output
```

For a chapter-to-test map, see the [Examples and Tests Index](./examples-index.md).

## Build and view the tutorial offline (optional):

```sh
mdbook build offside
mdbook serve offside
```
