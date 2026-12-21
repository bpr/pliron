# Offside Tutorial (pliron)

This directory contains an LLVM-tutorial-style onboarding track implemented with pliron
for **Offside**, a small Python-style indentation-sensitive language.

The tutorial is organized as progressive chapters in `offside/src/` and a single
runnable compiler example in `examples/offside/`.

## Local build

1. Install mdBook:
   `cargo install mdbook`
2. Build the book:
   `mdbook build offside`
3. Serve with live reload:
   `mdbook serve offside`

The tutorial prioritizes a beginner path with runnable, test-backed chapters.

## Run chapter tests

List available tests:

```sh
cargo test --example offside -- --list
```

Run all chapter tests:

```sh
cargo test --example offside -- --show-output
```

Run the example CLI end-to-end:

```sh
cargo run --example offside -- --input examples/offside/fibonacci.off --fn main --arg 5
```
