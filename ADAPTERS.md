# Writing a body-language adapter

A body adapter is an optional plugin that runs the indented body of a Deflang
definition. It does not implement Deflang phrases, modifiers, statements, hooks,
scopes, or variables. Those remain in the one Deflang kernel.

## Package a language library

An adapter and its language declaration can live together in one library:

```text
language/csharp/
├── library.toml
├── main.def
└── adapter.py
```

`library.toml` names the installable library:

```toml
name = "csharp"
version = "0.1.0"
```

`main.def` declares the Deflang body language and explicitly names its adapter:

```def
language csharp
    editor csharp
    adapter adapter.py:CSharpAdapter
```

The adapter module path is relative to the `.def` file containing the language
entry. The class name after `:` identifies the implementation. This keeps the
adapter choice visible alongside the language declaration.

After publishing the library, a program installs and imports it:

```console
def-lang install https://example.com/deflang-languages.git#language/csharp
```

```def
use csharp

csharp A0 greeting
    // C# body
```

`use csharp` loads the explicitly named Python adapter module. Importing an
adapter executes its Python code, so treat adapter libraries as executable
dependencies and install trusted sources.

## Implement the runtime contract

The adapter class declares its own version and the host interface version it is
written for, and implements three methods:

```python
class CSharpAdapter:
    version = "1"
    host_version = 1

    def prepare(self, engine, definition):
        # Compile or prepare this definition's body once.
        source = "\n".join(definition.body)
        return compile_csharp(source)

    def call(self, host, prepared, arguments):
        # Run the prepared body with these bound Deflang values and host callbacks.
        return prepared.invoke(arguments, host)

    def release(self, prepared):
        prepared.dispose()
```

`compile_csharp` and the returned object's methods above stand for the selected
C# toolchain and runtime. The adapter owns those details. It can instead prepare
an interpreter, JIT, virtual machine, or in-process native library.

`host` implements the shared `BodyHost` API: it exposes arguments, variables,
the answer, current file and program, phrase and line calls, output, and active
hook-cycle state. Values crossing the boundary are none, booleans, signed
64-bit integers, finite numbers, text, bytes, nested lists, text-keyed tables,
`Code`, and `Line`. Reject unsupported values with clear Deflang errors rather
than silently converting them.

The adapter returns one Deflang value or raises a Deflang error. The kernel
validates the result before it enters program state. Implementations should keep
loops and data-heavy work inside the foreign body and batch host interactions to
limit boundary overhead.

## The host interface, version 1

| `BodyHost` member | What it does |
|---|---|
| `argument(index)` | The bound argument `index`. |
| `answer` | The answer the running line can read, an error if none; can be set. |
| `get_variable(name)`, `set_variable(name, value)` | Read and write a variable. |
| `run(phrase)` | Run one phrase in the current scope; gives its answer. |
| `run_lines(lines)` | Run lines in the current call context. |
| `say(value)` | Send output. |
| `file`, `program` | The current file and program, as text. |
| `language`, `source` | The running definition's language and phrase. |
| `cycle` | The active hook cycle as a table, or `None`. |
| `get_cycle_state(name)`, `set_cycle_state(name, value)` | State of the active hook's owner. |

The `arguments` of `call` and `argument(index)` give the same portable values,
with `Code` and `Line` as `HostCode` and `HostLine`. A value that cannot cross is
refused before the adapter is called. What `call` returns is converted back, so an
adapter may return the `HostCode` or `HostLine` it was given.

A change an existing adapter could notice raises the version. The kernel refuses
an adapter written for another version, and a build made with another version is
stale. The C layout a native adapter uses between itself and its compiled code is
the adapter's own and is not part of this interface.

## Add ahead-of-time compilation

An adapter may also provide `compile` and `load` methods:

```python
def compile(self, engine, definitions, output_dir):
    # Return one serializable artifact record for every definition, or fail.
    ...

def load(self, engine, definition, artifact, module_dir):
    # Load that definition from the compiled build.
    ...
```

`compile` returns a dictionary keyed by each definition's zero-based index in
the list it received. Partial results are rejected: a body selected for AOT
must not silently fall back to interpretation. Include target and ABI details in
the adapter version or artifact metadata, and keep generated files under
`output_dir`.

If the artifacts depend on something outside the library's files, such as the
compiler, report it:

```python
def environment(self):
    # Text values that change when a rebuild is needed; None if it cannot be told.
    return {"dotnet": dotnet_version()}
```

## When a build is stale

A build is stale when a source or adapter input file is changed, added or removed,
when the host interface version differs,
when it was compiled for another platform, or when `environment()` returns
something else than it did. If `environment()` returns `None`, for example on a
machine without the compiler, the compiled build is still used. In a library (a
folder with `library.toml`) every file is an adapter input, except hidden files,
Python caches and build outputs; elsewhere only Python files are.

The manifest says how each body runs: `compiled`, `runtime` (the adapter prepares
it on its first call) or `language` (the language's `does` runs it). `compile`
prints these counts for each library adapter. Only definitions are compiled;
adapter-language bodies of hooks and entries are prepared at run time.

The kernel records adapter versions too. When a compiled program loads, it reads
the language entry, loads the same adapter, and checks its recorded version.

See [BACKENDS.md](BACKENDS.md) for the full Deflang value contract, performance
guidance, and the current Rust adapter example.
