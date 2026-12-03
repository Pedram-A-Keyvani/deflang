# Multilingual def-lang bodies

Programs are written in def-lang. The `language` feature lets each definition's
body be written in a language suited to its job. Def-lang still owns the phrases,
definitions, modifiers, statements, hooks, scopes, variables, and call behavior.
At a call, its kernel delegates the body to the adapter for that body's language.

For example, a def-lang program can define a phrase with a Rust body:

```def
use rust

rust A0 plus A1
    A0 + A1
```

The source line is def-lang. Only the indented body is Rust. The same design can
support Python, C#, Go, JavaScript, and other languages through their adapters.
This is the language feature to extend; whole-program source-to-source
translation is not the goal.

## One def-lang kernel, several body adapters

There is one set of def-lang semantics for a running program. The current Python
kernel reads `.def` files, resolves phrases, applies modifiers and flags, runs
statements and hooks, owns values and variables, and manages scopes. A
body-language adapter does not implement those language rules or parse def-lang
source. A future native build may replace the Python implementation with a
compiled runtime for those same semantics; it must not create a Rust-specific,
Go-specific, or other per-body-language kernel.

Each adapter implements a small lifecycle:

1. **Prepare** a definition's body when the definition is read or compiled.
2. **Call** the prepared body with def-lang arguments and a host context.
3. **Convert** its result or error back to a def-lang value or error.
4. **Release** compiled resources when the program ends or reloads the definition.

Adapter implementations are opt-in library plugins, not kernel builtins. A language
entry names its adapter explicitly with a relative module path and class, such as
`adapter adapter.py:RustBodyAdapter`. The kernel loads that module relative to the
file containing the language entry and registers it for that language. The
`language/rust` library in `deflang-lib` uses this mechanism; the kernel contains
only the shared protocol and loader. Builds track an adapter library's files, the target platform and the compiler an
adapter reports, and record how each body will run.
See [ADAPTERS.md](ADAPTERS.md) for the library layout and implementation steps.

The library declares the adapter's language name, while the adapter reports its
compiler/runtime requirements, supported value types, and supported host
operations. It can reject unsupported features clearly. Importing a language
library adds an adapter; it does not add another def-lang parser, phrase matcher,
or kernel.

## Shared body contract

`BodyHost` is the initial language-neutral host surface for non-Python adapters.
It exposes bound arguments, current file and program, answer get/set, variable
get/set, running one phrase or a sequence of lines, output, and the active hook
cycle and its owner-scoped state. Those calls enter the same active kernel
context, so modifiers, phrase resolution, hooks, and scopes still apply. Python
bodies keep receiving the existing kernel as `self` for compatibility.

The portable value set is `none`, booleans, integers, finite numbers, text,
bytes, lists, and text-keyed tables. Def-lang `Code` and delayed `Line` values
retain distinct tags; a line also carries its source file. Other Python objects,
non-text table keys, and non-finite numbers fail at the boundary with a def-lang
error. Adapters must translate the same tags and failures at their foreign
language boundary. Errors raised by host operations return through the body call
as def-lang errors.

The surface is versioned (`HOST_VERSION`, listed in [ADAPTERS.md](ADAPTERS.md)).
This Python-kernel host surface is a first contract, not yet a stable C ABI. A
native adapter can initially use a thin in-process bridge around these
operations. [NATIVE-INTERFACE.md](NATIVE-INTERFACE.md) proposes that boundary.
Before shipping standalone native applications, freeze a versioned C-compatible
value layout and callback table, define string/byte ownership and error buffers,
and measure callback cost. Batch argument and variable transfers; keep loops and data-heavy work inside the body. This avoids paying a
foreign call for every item while preserving callbacks for phrases and hooks.

Each adapter must expose both its usual runtime path and, where possible, a path
that emits native code. For example, Rust and Go can produce native objects;
C# can emit native code with an ahead-of-time toolchain or use a managed runtime;
JavaScript generally needs its VM/JIT for full language behavior. The adapter
reports whether it emits machine code ahead of time, uses a JIT, or needs an
interpreter/runtime. Do not start a new process or serialize JSON for every body
call. Compile once, reuse the result, pass values in batches, and keep loops
inside the body language. “Any language” is an open adapter interface, not a
promise that every language can be ahead-of-time compiled with identical costs.

## Native application output

The target is a native executable in which any body language keeps what it offers,
such as concurrency. [MACHINE-CODE.md](MACHINE-CODE.md) is the design and its
stages; [NATIVE-INTERFACE.md](NATIVE-INTERFACE.md) is the proposed interface
between the native runtime and compiled bodies, tried out with Rust and Go bodies
in [native/](native/README.md). There is no native runtime yet.

There are two distinct milestones. A native body adapter can compile selected
definition bodies to machine code while the current Python kernel still handles
phrases and runtime behavior. This accelerates those bodies, but the application
still needs Python. The user's eventual goal—one native executable—also needs a
native def-lang runtime. Compiling the current Python files or only the bodies
cannot produce that on its own.

For the full native build, the frontend should resolve source into one canonical
def-lang representation (IR): definitions and their phrase patterns, flags,
modifiers, statements, hooks, scopes, variable operations, language-body
references, source locations, and the dynamic operations that remain. The
existing Python kernel remains the behavioral reference while the IR is
introduced. A native kernel backend lowers that IR to machine code and links
body functions compiled by the selected adapters. Thus `language rust` changes
how a definition body is compiled; it does not select or generate a Rust
def-lang kernel.

The compiler now writes an initial JSON-compatible IR snapshot to a neighboring
`NAME.defbuild.ir.json` file, so another backend can read it without unpickling
Python objects. It records root definition references,
all definition records, patterns as regex text, body language and source, flags
and visibility modes, entry records and replacement links, aliases, file
settings, and recorded runtime lines. Hook bodies are definition records too.
It also contains the reference kernel's phrase candidate index: each pattern's
required literal words, a word-to-pattern inverted index, and patterns that must
always be considered. Alias rules preserve their application order. The regex matcher
still decides whether a candidate matches; indexes may only reduce the candidate
set, never decide a match by themselves.
IR generation validates that every pattern appears in the postings implied by its
required words, so a stale or incomplete index is rejected before it can be used.

This is an inspectable schema prototype; the current runner does not execute it,
and no native kernel backend consumes it yet. The build manifest hashes the
JSON file, while freshness checks only require the sidecar to exist; the Python
runner does not read a potentially large IR snapshot on each run. An IR consumer
can pass the manifest digest to `load_ir()` for integrity checking and schema
validation. `IRPhraseIndex` provides the same candidate filtering and regex
matching over the loaded records without reconstructing Python `Definition`
objects, applies aliases in their recorded order, and can filter file-only
definitions when given the current file. Its `ranked_matches()` applies fixed
word precedence, phrase wrapping, and duplicate resolution for supplied scopes.
It is not a complete replacement parser: expression parsing, evaluation, and
language-defined behavior still belong to the kernel. `IRExpressionParser`
builds language-neutral literal, name, and call nodes and preserves the
`values`, `written`, and `kept` argument modes. `evaluate_expression()` walks
those nodes through kernel-provided variable lookup and phrase-call callbacks.
Compare behavior with the Python reference before using IR for code generation.

The native executable contains the lowered def-lang runtime and compatible
body implementations. Phrase matching, variable access, hooks, and modifiers
run in the compiled runtime. Body-to-kernel callbacks use a small in-process
ABI; they do not start another process. Static semantics should compile directly
to machine code. If a program defines or changes behavior at runtime, the build
must either compile that operation into the runtime, JIT-compile it, or require
an explicitly selected runtime mode.

At build time, each language adapter receives a body plus its def-lang call
contract and returns native code or a clear “cannot compile this body” result.
The kernel backend receives the canonical IR. The linker records target
architecture, operating system, ABI version, adapter versions, dependencies,
and source maps. A compiled app may bundle any required runtime libraries; its
file layout is an implementation detail.

Def-lang supports definitions and behavior changes while a program runs. Static
builds must preserve those semantics through one of these explicit paths:

- compile the dynamic operation into the native runtime;
- JIT-compile newly added or changed definitions when they appear; or
- require an explicit dynamic-runtime mode for the affected feature.

There should be no silent switch to an interpreter (`def-lang run` says when it
ignores a stale build). A build should say which features use AOT code, JIT code,
or a runtime, and compilation should fail if the selected profile forbids a
required mode.

Python needs a deliberate policy. Arbitrary Python cannot be guaranteed to
compile ahead of time to equivalent native machine code. The Python adapter can
offer a restricted AOT-compilable subset, a compatible JIT, or an explicitly
included CPython runtime. The build must identify which path each body uses.
If the requirement is that every instruction runs as native machine code, then
unsupported dynamic Python features must be rejected or expressed in a
compilable subset.

## Compilation and execution

### Current implementation status

The runtime now has an internal body-adapter lifecycle. Python definitions run
through the reference adapter and are prepared once per definition. Non-Python
adapters receive `BodyHost` at each call. An adapter may optionally implement
`compile(engine, definitions, output_dir)` and
`load(engine, definition, artifact, module_dir)`; the current build format stores
its serializable artifact records and adapter versions alongside generated
files in `NAME.defbuild.modules/`. A compiler must account for every definition
it receives, so a compiled body cannot silently fall back to interpretation.

This is groundwork, not a native executable yet: Rust is an optional body adapter
provided by the `language/rust` library in `deflang-lib`, and there is no compiled
def-lang kernel. The existing `compile` command still saves the kernel snapshot
and recorded lines. A standalone native executable needs the shared IR lowered
to a native kernel, plus adapters for any non-Python bodies in the program.

The Rust body adapter is provided by the `language/rust` library in `deflang-lib`.
With `rustc` installed, `def-lang compile` builds Rust definitions together into
an optimized shared library and the current kernel calls them in-process. The
Rust body contract supports none, booleans, signed 64-bit integers, finite
numbers, text, bytes, nested lists and text-keyed tables, `Code`, and `Line`.
Rust bodies can call def-lang phrases and lines, read current file, program, and
definition metadata, read and write variables, the answer, and active hook cycle
state, and send output through `BodyHost` callbacks. An interpreter run compiles
each Rust definition once on its first call. This adapter validates native body
calls and the value ABI, but the application still runs the Python kernel.

```def
use rust

rust A0 plus A1
    Ok(Value::Int(A0.as_int()? + A1.as_int()?))
```

`def-lang compile PROGRAM` should:

1. Read def-lang source and libraries with the normal kernel rules.
2. Resolve each definition, including its body language, modifiers, flags,
   statements, and hooks.
3. Ask each language adapter to compile its bodies for the selected native
   profile, or report its required JIT/runtime mode.
4. Link body implementations with the def-lang runtime and store target, adapter
   and ABI versions, dependencies, dynamic-feature modes, and source locations.

Today, at runtime, the same def-lang kernel loads the artifact. It dispatches each
call to the adapter named by that definition. It does not select a different
kernel for Rust or JavaScript. Definitions made or reloaded at runtime go through the
same adapter preparation path.

The current Python `compile` command is only a saved kernel snapshot; it replays
lines through the same parser and evaluator. The Python implementation remains
the reference behavior. Native compilation must preserve that behavior for
phrase resolution, statements, modifiers, hooks, values, errors, and reloads.

## Performance target

For a compiled program, each body should be compiled once and called in-process
when its adapter allows. Def-lang's call overhead should be small compared with
the work in a body. Measure adapter startup, body compilation, native call cost,
argument conversion, callbacks, JIT warmup, and body execution separately.

An initial local microbenchmark after warm-up shows why body size matters.
Through `Execute.call`, a two-integer addition took about 2.8 μs in Python and
9.7 μs in the Rust adapter. A body that summed 10,000 integers in a loop took
about 304 μs in Python and 13.5 μs in Rust. These are single-machine prototype
measurements, not performance guarantees. The FFI boundary costs more for tiny
calls, while work kept inside the native body can be substantially faster.

The goal is native execution for the whole statically compiled application when
the selected language adapters support it. If a body uses a JIT or an embedded
runtime, its startup and warmup costs are measured and reported. Frequent calls
or tiny operations across adapters have proportionally more overhead, so
developers should put meaningful work in each body.

## Rollout

Done, with the Python kernel as the host:

- Python execution is behind the adapter lifecycle, as the reference adapter.
- `BodyHost` is the versioned host interface (version 1) for other adapters.
- The Rust adapter in deflang-lib compiles bodies ahead of time and calls them in
  process. Builds record how each body runs and are refused when stale.
- `compile` writes an IR snapshot and phrase index, which nothing executes yet.
- A differential test and benchmarks in deflang-sample compare interpreted and
  compiled runs.

Done toward machine code, not yet used to run programs:

- A native body interface (version 2). Rust and Go bodies pass its harness.
- `def` bodies without nesting or statements are trees in the IR.
- `compile --native` builds an executable without Python for numeric programs
  ([native/compiler](native/compiler/README.md)).

Ahead, as staged in [MACHINE-CODE.md](MACHINE-CODE.md):

1. Kernel behavior in the native runtime, with concurrency.
2. Native library words, then behavior added while a program runs.

The Python kernel remains the reference for behavior. Other languages join as
backends of the native interface and state whether they produce machine code ahead
of time, need a JIT, or need an interpreter.
