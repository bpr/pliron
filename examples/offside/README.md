# Offside Example

This directory contains the runnable Offside compiler example used throughout
the Offside tutorial. It is part of the tutorial's chapter-by-chapter
learning path, and can also be read and used independently as a small
end-to-end compiler/JIT pipeline built using pliron.

Unlike the Kaleidoscope example (which uses the `combine` parser combinator
library and brace-delimited blocks), Offside uses Python-style indentation
(the off-side rule), a standard Rust `Iterator`-based lexer that emits
`Indent`/`Dedent`/`Newline` tokens, and a hand-written recursive-descent
parser with Pratt / precedence-climbing expression parsing.

Each file has unit tests that verify the behavior of its components in isolation.
You can run these tests to understand the expected behavior of each piece and to
experiment with changes.

## What this example does

The example accepts an Offside source file, lexes and parses it into an AST,
lowers it through pliron's IR into LLVM IR, and JIT-executes a chosen function.

The main entry point is [`main.rs`](main.rs), which wires together:

- [`ast.rs`](ast.rs): AST node definitions and pretty printer.
- [`lexer.rs`](lexer.rs): `Iterator`-based tokenizer implementing the off-side rule (`Newline`, `Indent`, `Dedent`).
- [`parser.rs`](parser.rs): recursive-descent statement/block parser with Pratt expression parsing.
- [`dialect.rs`](dialect.rs): the Offside dialect definitions.
- [`from_ast.rs`](from_ast.rs): lowering from the AST into the Offside dialect.
- [`to_llvm.rs`](to_llvm.rs): conversion from the Offside dialect into the LLVM dialect.
- [`jit.rs`](jit.rs): JIT execution and host-side glue.

## Use it independently

From the repository root, run:

```sh
cargo run --example offside -- --input examples/offside/fibonacci.off --fn main --arg 5
```

You can swap in any other Offside source file that follows the same language subset.
For example, the repository includes:

- [`factorial.off`](factorial.off)
- [`fibonacci.off`](fibonacci.off)

A minimal independent workflow is:

1. Write an Offside program in a `.off` file.
2. Pick the function you want to execute with `--fn`.
3. Pass a single integer argument with `--arg`.
4. Run the example with `cargo run --example offside -- --input <file> --fn <name> --arg <value>`.

For example, if your program defines `main(x)`, you could run:

```sh
cargo run --example offside -- --input path/to/program.off --fn main --arg 42
```

*Note*: We currently only support a single integer argument and single result, for simplicity.
The example can be extended (as an exercise) to support more complex inputs if desired.

## Working through the tutorial

The tutorial chapters in `offside/src/` explain the same pipeline in smaller
steps. Reading them in order is helpful if you want to understand how the lexer,
parser, lowering, and JIT pieces fit together, but it is not required to run or
experiment with the example.
