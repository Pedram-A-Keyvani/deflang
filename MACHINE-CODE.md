# Compiling def-lang to machine code

Status: proposal. Stages 1 to 4 are implemented: a small part of def-lang
compiles to a native executable (`native/compiler`).

## Target

A compiled program is a native executable: a native def-lang runtime linked with
bodies compiled by their own languages. The Python kernel remains the reference
for behavior and the compiler frontend at build time. It is not what runs a
compiled program.

The reason is that a body should keep what its language offers, such as
concurrency, and a Python kernel at the center limits that.

## Any body language

Bodies can be written in Rust, Go, C#, or any language with a backend. Nothing in
the runtime or its interface may depend on one of them. The common boundary is a
versioned C ABI, which a backend maps to its language:

- the execution context is a handle passed explicitly, never found through the
  current thread, since goroutines and C# tasks move between threads;
- values crossing the boundary are copied or held by runtime handles, with stated
  ownership, so that no side keeps pointers into another's garbage-collected heap;
- a backend states what it needs linked in (its runtime, libraries) and whether it
  produces machine code ahead of time, needs a JIT, or needs an interpreter;
- a program is built with only the toolchains of the languages it uses.

| Language | Route to machine code (only Rust and Go are tried, in [native/](native/README.md)) |
|---|---|
| Rust, C, C++, Zig | native objects with a C ABI |
| Go | `-buildmode=c-archive`, with the Go runtime linked in |
| C# | NativeAOT library with unmanaged entry points |
| JavaScript, Python | an embedded engine: not ahead-of-time machine code, so only on request |

Several language runtimes in one process can interfere, for example through signal
handling. Each combination has to be tested before it is called supported.

The Rust adapter's current interface does not meet these rules: it finds the call
by thread, and its value layout is private. It becomes the first backend of the
new interface.

## What the Python kernel allows today

Tested with Rust bodies on an 8-core Linux machine:

| Test | Result |
|---|---|
| 4 threads inside one body, each doing the work of the 1-thread run | same wall time (0.36 s), 4 times the CPU time: they ran in parallel |
| calling the host from a spawned thread | does not compile: the host handle cannot cross threads |

So self-contained parallel work inside a body already works. What does not:
threads that use phrases, variables, or output; bodies running concurrently
through def-lang; and work that continues after a call while still using the
host. The kernel keeps the current variables, answers, and scopes as one mutable
state.

Machine code alone does not remove these limits. The native runtime and its body
interface have to be designed for concurrency from the start.

## Parts

| Part | Role |
|---|---|
| Frontend (existing Python kernel, build time) | reads sources, resolves phrases, runs what shapes the language (flags, modifiers, reading statements), writes IR |
| IR | definitions, and each `def` body as a tree whose calls name definition ids |
| Body backends (language libraries) | compile their bodies to native objects |
| Native runtime | calls, variables, scopes, hooks, errors, values |
| Linker | produces the executable and records versions and targets |

The runtime is shared by all body languages and ships prebuilt for each platform.
The language it is written in is invisible to bodies.

## Concurrency requirements for the runtime

- The current variables, answers, scopes, and hook cycle belong to an execution
  context passed with each call, never to global state.
- The host handle can be used from any thread. Each new thread or task gets its
  own context, derived from its caller's.
- Shared variables have defined behavior under concurrent access.
- A language that needs its own runtime (Go, .NET) links it in; the body
  interface must not assume one thread or one scheduler.
- def-lang gets no new concurrency syntax from this design. Libraries can offer
  phrases for it.

This is a new, thread-safe, native body interface, and a new host version.

## Python bodies

This is the largest consequence of the target. deflang-lib has about 105 Python
definition lines, including core words such as `+` and `for each`, and many call
back into the kernel with `self.run`. An executable without Python needs those
words in a compiled language.

| Option | Effect |
|---|---|
| Write native versions of the library words (recommended) | no Python in the executable; two implementations to keep identical |
| Embed CPython for Python bodies | everything works sooner; Python's limits remain wherever those bodies run |
| Compile a subset of Python | large separate project |

Recommended: native versions for the core words, and embedded CPython only as a
mode the user asks for, for their own Python bodies. Flags, modifiers, and
reading statements that run only at build time can stay Python.

## Performance baseline

One Linux machine (Python 3.14.4, rustc 1.100.1), best of several runs. The loop
sums `n * n` through `for each`, `numbers from`, `is`, `+`, and a one-line `def`.

| Measurement | Time |
|---|---|
| def loop in the current kernel, per iteration | about 78 us |
| the same loop in plain Python, per iteration | 0.034 us |
| hand-written Rust body, 1,000,000 iterations, whole call | 693 us |

The cost is dispatch, not arithmetic: the kernel reclassifies each line, checks
hooks and scopes, and rebuilds every `def` call. The native runtime has to
resolve this at build time.

## Stages

Each stage ends with a check that decides whether the next one starts.

1. **Benchmarks and differential test.** A runner that executes a program in the
   reference kernel and compiled, and requires the same values, output, and error
   messages.
2. **Native interface.** Specify the C ABI
   ([NATIVE-INTERFACE.md](NATIVE-INTERFACE.md)) and prove it with the same small
   test bodies in Rust and Go, including host calls from several threads and
   goroutines. Two unlike languages come first so the interface does not take the
   shape of one.
3. **Body trees in the IR.** The frontend lowers `def` bodies. A small IR
   evaluator, used only in tests, shows the trees are complete.
4. **First executable.** A minimal runtime, native `+ - * /`, comparisons, `is`,
   `numbers from`, `for each`, and calls between `def`s. Check: the loop at
   1,000,000 iterations runs without Python, within 3 times the hand-written Rust
   body (about 2 ms), and passes the differential test.
5. **Kernel behavior.** Variables, scopes, hooks, errors, and the concurrency
   requirements, with one program that mixes Rust and Go bodies. Memory comes
   first: [NATIVE-MEMORY.md](NATIVE-MEMORY.md), whose first step is done.
6. **Libraries and dynamic features.** Native library words, then behavior added
   while running. That needs phrase matching in the runtime that agrees with
   Python's regular expressions, or a mode the build names explicitly.

A feature the compiler does not support fails the build with its source line.

## First executable

`def-lang compile --native` builds one; [native/compiler](native/compiler/README.md)
says what it compiles and how it differs from the interpreter. The check of stage 4,
on the machine of the baseline below:

| Loop of calls, 1,000,000 iterations | Time |
|---|---|
| native executable, whole process (best / median, over several runs) | 1.65–2.1 / 1.8–2.2 ms |
| the same without writing small `def`s where they are called | 3.5 ms |
| an executable that only prints a number | 0.4 ms |
| hand-written Rust body, whole call | 0.7 ms |

The limit was about 2 ms. The result is at the limit: under it on a quiet
machine, slightly over it under some load. Reaching it took two optimizations:
code specialized for the kinds of values, and small `def`s inlined.

## Body trees

The IR (version 2) gives each `def` definition either its lines as trees whose
calls name definition ids, or the reason it has none; `bodies.py` describes the
format. Not lowered yet: nested lines, statements, modifiers, declarations,
hooks, definitions that keep their arguments' words, and lines reading a name
that is neither an argument nor set by the body. A record only fails a build once
a compiler needs that body.

The trees are the reading at the end of the build, with every definition known.
A name handed to a phrase as words counts as one the body may set, so a compiler
still has to handle the case where it was not set.

## Compiling `def` bodies and the runtime

`def` bodies have no language of their own to compile them, so the compiler needs
a code generator.

| Option | For | Against |
|---|---|---|
| Cranelift inside the prebuilt compiler (recommended) | users need no extra language toolchain for `def` | more lowering work; less optimized than `rustc` |
| Generate Rust, build with `rustc` | less work; well optimized | every user needs Rust, even for a Go program |
| Generate C | small step; a C compiler is often present, and cgo needs one | quality and behavior vary by compiler |

Recommended: write the runtime in Rust for its thread-safety checks, and ship it
prebuilt. Linking still needs the platform's linker.

## Decisions needed

1. **May a compiled executable contain Python?** Recommended: only when asked for.
2. **Integers.** Decided: compiled integers are 64-bit, and overflow is an error.
3. **Shared variables under concurrency.** Recommended: each read and write is
   atomic, and libraries offer locks for anything larger.
4. **How native library words are declared.** Either a second body for the same
   phrase in another language (new syntax), or a separate native library that
   replaces the phrase with `replaces`-like rules. Needs its own short design.
5. **Code generator for `def` bodies.** Decided: Cranelift inside the prebuilt
   compiler, so a program needs only the toolchains of its own body languages.
