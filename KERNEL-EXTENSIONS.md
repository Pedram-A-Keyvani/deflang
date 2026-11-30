# Extending the kernel with hooks

Hooks let a library add behavior at specific points in the interpreter, such as when
a definition runs or a file loads. A hook is declared in a `.def` entry and runs only
when that entry is used. This guide covers the hook model; [KERNEL.md](KERNEL.md)
describes the interpreter and its state tree.

## Declare and apply a hook

Add a `hook CYCLE PHASE in LANGUAGE` field to an entry. A modifier's hook runs when
the modifier appears before a line:

```def
modifier timed
    hook call start in python
        owner = self["cycle"]["owner"]
        self["cycle"]["state"][owner]["started"] = True
    hook call end in python
        owner = self["cycle"]["owner"]
        if self["cycle"]["state"][owner]["started"]:
            self.say("finished " + self["cycle"]["text"])

timed def double A0
    A0 * 2

say double 21
```

The `define` cycle runs while `double` is declared. The other hooks are attached to
`double` and run when it is called. A modifier written before an ordinary line can
also add `file` hooks to imports or `line` hooks to that line. Languages and flags on
a definition can add hooks to it too. An entry's own hooks apply to its `does` body.

## Cycle types

| Cycle | Covers | Common uses |
|---|---|---|
| `file` | Reading or reloading an imported file | file setup, tracing imports |
| `line` | Running a statement or expression | logging, tracing |
| `define` | Creating a definition or handling a modifier-prefixed name | metadata, visibility |
| `call` | Calling a definition | validation, timing, caching |
| `body` | Running a definition's body | tracing or wrapping body execution |
| `scope` | Entering a variable scope | request-local state, temporary bindings |

Each cycle has `start`, `body`, and then either `end` or `error` phases. The engine
always performs its cleanup. Hooks run only when one has been applied; ordinary
programs pay no hook-dispatch cost for unused cycles.

## Cycle state

While a hook runs, `self["cycle"]` describes that cycle:

| Field | Meaning |
|---|---|
| `id` | Unique cycle number |
| `name`, `phase` | The cycle and current phase |
| `text` | Source text, when the cycle has it |
| `definition` | The definition involved, when there is one |
| `file` | The file the operation is acting on |
| `owner` | The entry supplying the current hook, such as `local_time/timed` |
| `state` | Mutable scratch dictionaries, grouped by `owner` |
| `error` | The exception during an `error` phase |
| `depth` | Nesting depth for this cycle type |

Fields that do not apply to a cycle may be absent or empty. The engine sets `owner`
while each hook runs. Use it as the key in `state` to avoid collisions between
libraries. `file` and `owner` have different meanings: the former identifies the
operation's source; the latter identifies the hook's entry.

## Ordering and errors

- `start` hooks run in application order: hooks on the line first, then hooks on its
  definition. `end` and `error` hooks run in reverse order.
- Nested cycles are independent. While a hook runs, its own def-lang lines do not
  start more cycles; this prevents a hook from recursively calling itself.
- An error in a hook stops the operation. Error hooks can inspect the original
  exception in `self["cycle"]["error"]`; they cannot suppress it.
- Cleanup runs even when a hook or operation fails.

## Compiled programs

Hooks are definitions and are included in compiled builds. `file` and `define` hooks
run while the build reads its sources. `call`, `body`, `line`, and `scope` hooks run
when the compiled program executes. Recompile after changing a source file; builds
that include it become stale.
