# Proving the native body interface

> Part of the first def-lang, written in Python. Current work is in
> [deflang-c](https://github.com/Pedram-A-Keyvani/deflang-c).

This folder tests [NATIVE-INTERFACE.md](../NATIVE-INTERFACE.md). It is not the
native runtime.

| File | What it is |
|---|---|
| `body.h` | the interface, as the specification writes it |
| `harness.c` | a stand-in for the runtime, and the conformance tests |
| `rust/dl.rs`, `rust/bodies.rs` | the interface for Rust, and the test bodies |
| `go/dl.go`, `go/helpers.h`, `go/exports.go`, `go/module.c` | the interface for Go |
| `go/bodies.go` | the same test bodies in Go |
| `other_version.c` | a module that must be refused |

Run the tests from the folder that holds `deflang`:

```console
python3 -m unittest deflang.tests.test_native
```

They need Linux or another POSIX system and `gcc` (or `$CC`). Rust tests need
`rustc` (or `$RUSTC`), Go tests need Go 1.22 or newer (or `$GO`) with cgo; a test
whose tools are missing is skipped.

## What passes

- The conformance tests, with Rust bodies and with Go bodies.
- Both in one program: values pass between them, threads and goroutines call the
  host at once, panics stay inside, an interrupt cancels both, and detached work of
  both finishes.
- Both linked statically into one executable.

## Measured

One 8-core Linux machine (Go 1.27.4, rustc 1.100.1), best of 15 rounds, modules
loaded as shared libraries. Linking statically changes little.

| Call across the interface | Rust | Go |
|---|---|---|
| empty body | 31 ns | 91 ns |
| a body that calls one phrase | 36 ns | 170 ns |
| summing 10,000 integers read one by one | 59 us | 605 us |
| the same, read in bulk | 7.4 us | 12.5 us |

The harness does less per call than a runtime will. For scale, an empty Rust call
through the Python kernel takes about 9 us.

## Not proven yet

- Behavior under a real runtime: hooks, scopes, and reading text.
- Other languages, other operating systems and processor types.
- A Rust panic's own message: the caller is told only that the body panicked, and
  Rust prints the rest to stderr. Go's message reaches the caller.
- Data races: thread sanitizing covered the harness, not the compiled Rust code,
  and Go's race detector did not start inside the C harness.
- Signals other than the interrupt.
