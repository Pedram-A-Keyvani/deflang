# Proving the native body interface

This folder tests [NATIVE-INTERFACE.md](../NATIVE-INTERFACE.md). It is not the
native runtime.

| File | What it is |
|---|---|
| `body.h` | the interface, as the specification writes it |
| `harness.c` | a stand-in for the runtime, and the conformance tests |
| `rust/dl.rs` | the interface for Rust |
| `rust/bodies.rs` | the bodies the tests call |

Run the tests from the folder that holds `deflang`:

```console
python3 -m unittest deflang.tests.test_native
```

They need Linux or another POSIX system, `gcc` (or `$CC`) and `rustc` (or
`$RUSTC`). For timings, build as `tests/test_native.py` does and run
`harness --bench bodies.so`.

## Measured

One Linux machine, best of 15 rounds, with this harness:

| Call across the interface | Time |
|---|---|
| empty body | 31 ns |
| a body that calls one phrase | 35 ns |
| summing 10,000 integers read one by one | 59 us |
| the same, read in bulk | 7.4 us |

The harness does less per call than a runtime will. For scale, an empty Rust call
through the Python kernel takes about 9 us.

## Not proven yet

- Go bodies, and two language runtimes in one program.
- Behavior under a real runtime: hooks, scopes, and reading text.
- A Rust panic's own message: the caller is told only that the body panicked, and
  Rust prints the rest to stderr.
- Thread sanitizing covers the harness, not the compiled Rust code.
