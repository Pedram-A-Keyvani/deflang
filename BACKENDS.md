# Multilingual def-lang bodies

Programs are written in def-lang. The `language` feature lets each definition's
body be written in a language suited to its job. Def-lang still owns the phrases,
definitions, modifiers, statements, hooks, scopes, variables, and call behavior.
At a call, its kernel delegates the body to the adapter for that body's language.

For example, a def-lang program can define a phrase with a Rust body:

```def
rust A0 plus A1
    A0 + A1
```

The source line is def-lang. Only the indented body is Rust. The same design can
support Python, C#, Go, JavaScript, and other languages through their adapters.
This is the language feature to extend; whole-program source-to-source
translation is not the goal.

## One def-lang kernel, several body adapters

There is one def-lang kernel implementation for a running program. It reads
`.def` files, resolves phrases, applies modifiers and flags, runs statements and
hooks, owns values and variables, and manages scopes. A body-language adapter
does not implement those language rules or parse def-lang source.

Each adapter implements a small lifecycle:

1. **Prepare** a definition's body when the definition is read or compiled.
2. **Call** the prepared body with def-lang arguments and a host context.
3. **Convert** its result or error back to a def-lang value or error.
4. **Release** compiled resources when the program ends or reloads the definition.

The adapter declares its language name, compiler/runtime requirements, supported
value types, and supported host operations. It can reject unsupported features
clearly. Adding `language rust` adds a body adapter; it does not add another
def-lang parser, phrase matcher, or kernel.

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

This Python-kernel host surface is a first contract, not yet a stable C ABI. A
native adapter can initially use a thin in-process bridge around these
operations. Before shipping standalone native applications, freeze a versioned
C-compatible value layout and callback table, define string/byte ownership and
error buffers, and measure callback cost. Batch argument and variable
transfers; keep loops and data-heavy work inside the body. This avoids paying a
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

The preferred compiled artifact is a native executable containing the compiled
def-lang program, its kernel/runtime support, and its compiled body-language
implementations. The frontend resolves phrases, modifiers, statements, and
hooks before code generation where their behavior is static. The native backend
emits machine code for those operations and links compatible body objects into
the same application. Calls between bodies use direct calls or a small in-process
ABI; they do not cross a process boundary.

At build time, each language adapter receives a body plus its def-lang call
contract and returns native code or a clear “cannot compile this body” result.
The linker records target architecture, operating system, ABI version, adapter
versions, dependencies, and source maps. A compiled app may bundle any required
runtime libraries; its file layout is an implementation detail.

Def-lang supports definitions and behavior changes while a program runs. Static
builds must preserve those semantics through one of these explicit paths:

- compile the dynamic operation into the native runtime;
- JIT-compile newly added or changed definitions when they appear; or
- require an explicit dynamic-runtime mode for the affected feature.

There should be no silent switch to an interpreter. A build should say which
features use AOT code, JIT code, or a runtime, and compilation should fail if the
selected profile forbids a required mode.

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

This is groundwork, not native output yet: there is no Rust, C#, Go, JavaScript,
or machine-code adapter in this repository, and the existing `compile` command
still saves the def-lang kernel snapshot and recorded lines. `--backend` and a
standalone native executable should be added only after the shared host/value
contract and one real adapter establish what the ABI needs to support.

`def-lang compile PROGRAM` should:

1. Read def-lang source and libraries with the normal kernel rules.
2. Resolve each definition, including its body language, modifiers, flags,
   statements, and hooks.
3. Ask each language adapter to compile its bodies for the selected native
   profile, or report its required JIT/runtime mode.
4. Link body implementations with the def-lang runtime and store target, adapter
   and ABI versions, dependencies, dynamic-feature modes, and source locations.

At runtime, the same def-lang kernel loads the artifact. It dispatches each call
to the adapter named by that definition. It does not select a different kernel
for Rust or JavaScript. Definitions made or reloaded at runtime go through the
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

The goal is native execution for the whole statically compiled application when
the selected language adapters support it. If a body uses a JIT or an embedded
runtime, its startup and warmup costs are measured and reported. Frequent calls
or tiny operations across adapters have proportionally more overhead, so
developers should put meaningful work in each body.

## Rollout

1. Specify the body host context and value/error contract from existing Python
   body behavior.
2. Refactor Python execution behind the adapter lifecycle without changing its
   semantics; this becomes the reference adapter.
3. Add one native adapter, starting with Rust, that prepares and calls bodies
   through an in-process ABI while using the same def-lang kernel.
4. Add conformance examples that exercise `language`, modifiers, statements,
   hooks, scopes, errors, and callbacks across body languages.
5. Add C#, Go, JavaScript, and other adapters as native toolchains or runtimes
   permit. Each adapter must pass the same conformance checks and state whether
   it provides AOT, JIT, or runtime execution.
