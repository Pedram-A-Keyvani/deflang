# Kernel reference

**Status:** reviewed and implemented through the rollout in section 8.

The interpreter keeps one state tree, the **kernel**. Libraries add words as
**entries**; the built-in vocabulary is `python` and `use`. This reference describes
how lines are read, where state lives, and how hooks extend interpreter behavior.

Use these sections as a reference:

1. **Words** are declared as entries in library files (sections 2 and 4).
2. **State** lives in `self[...]`; actions are methods (section 3).
3. **Behavior** is attached to lines and definitions as cycle hooks (section 5).

## 1. Principles

- The kinds are fixed: `language`, `flag`, `modifier`, `statement`. Names are strings,
  so libraries can add entries without changing the kernel.
- Any file may add an entry. Replacing one from another file needs an explicit
  `replaces FILE`; built-in entries cannot be replaced.
- Flags apply to every language; modifiers stack in any order, each applied in turn.
- The word for a value slot is **variable**, not "state".
- Each library has one job and uses what it needs, so it works and checks on its own.
  `core` bundles the everyday libraries in reading order. A library does not decide
  where its inputs come from: the program does (for example, `server on port`).

## 2. Lines

### 2.1 Kinds

| Line | Shape | Example |
|---|---|---|
| definition | `[modifiers] language[flags] pattern`, then an **indented body** | `internal def[written] repeat A0 times : A1`, with its body one level in |
| entry | `KIND NAME`, then **indented fields** | `language html`, with `editor html` one level in |
| modifier on a line | one or more modifiers, then the rest of the line | `shared visits is 0` |
| statement | a whole line the reader knows | `use core`, `comment is #`, `indent 2` |
| expression | anything else | `say 2 + 3` |

An indented body or field block starts one level in and ends at the next line of
level 0. Elsewhere an indented line belongs to the line one level above, which must have
left an answer, and runs only if that line ran and the answer is `True`.

An answer lasts for one more line. There is none until a line sets one:

- A line can read the answer the line before it on its level left.
- After a line, its level keeps only the answer that line set itself.
- A line's indented lines start without an answer.
- A statement, a comment and an empty line leave the answers as they are.
- A phrase a body runs is part of the line running now.
- The first line a `def[written]` runs can read what the calling line can; an
  ordinary `def`, like anything with variables of its own, starts without an answer.
  Either way, what its last line of level 0 left is set by the calling line.

Reading `self["answer"]` when there is none is an error.

The reader classifies a line from its start, in this order:

1. Empty, or starting with the comment marker: nothing.
2. Indented: a body, a field, or a line belonging to the one above; it is not
   classified further.
3. A statement: `use`, `comment is`, `argument is`, `indent`, `error`, `` `…` ``.
4. An entry: `language`, `flag`, `modifier` or `statement`, then a name.
5. A modifier: take off the first one, apply it, and classify the rest again. (This is
   how modifiers stack.)
6. A language word directly followed by a space or `[`: a definition.
7. Anything else: an expression.

At the start of a line, a language word always begins a definition, and the four kind
words always declare an entry. Elsewhere those words can be used normally.

### 2.2 Definition lines

```
[modifiers] language[flags] pattern
    BODY
```

```
internal def[written] repeat A0 times : A1
    ...
python say A0
    self.say(A0)
html card A0
    <p>A0</p>
def[regex] (A0: \d+)% or (A0: \d+) percent
    return number(A0) / 100
```

- **In front:** modifiers, which say where the definition is visible.
- **Right after the language, with no space:** flags, which say how it works.
- **After at least one space:** the pattern, with no exceptions. It may start with any
  word or with `[`: `def python temperature A0` has the pattern
  `python temperature A0`; `def [ A0 ] first` has the pattern `[ A0 ] first`
  (`[A0]` without spaces is one fixed word).
- **After the pattern, one level in:** the body. It ends at the next line of level 0.
- An argument followed immediately by a symbol (`A0 and A1, as A2`) is the argument,
  then the symbol.

### 2.3 Flags

1. A `[` directly after the language opens flags: `def[…]`. After a space, `[` belongs
   to the pattern: `def [1, 2] doubled`.
2. Several flags are comma-separated, in any order: `def[written, regex]`.
3. A flag with `words` writes them out: `def[cache 60 seconds]`. Flags are always
   written out, never as variables: the editor, `check` and reloading must know them
   without running the program.
4. No flags means no brackets; `def[]` is an error.
5. An unknown flag is an error naming the available flags. Every language takes every
   flag. The flag formerly written `as written` is named `written`, like every entry's
   name.

## 3. The tree

A Python body gets the kernel as `self` and reads or changes the tree as `self[...]`.
The following is a schematic (some values are views or live data, not literals):

```
kernel = {
  "language":    { NAME: entry },    # languages: how a body runs
  "flag":        { NAME: entry },    # how one definition works
  "modifier":    { NAME: entry },    # where something is visible
  "statement":   { NAME: entry },    # whole lines the reader knows
  "definitions": [definition, ...],  # in creation order: it decides reading
  "aliases":     { phrase: words },  # X means Y
  "files":       { PATH: {"comment": "//", "argument": "A", "indent": 4,
                          "variables": {name: value},
                          "names": {NAME: (FILE, NAME)}} },  # shared per-file settings
  "shared":      { (FILE, NAME): value },
  "variables":   the running code's: its def call's own, its file's, its shared names
  "file":        the file running now
  "program":     the program's folder
  "answer":      the answer the running line can read (see section 2.1)
  "store":       { LIBRARY: {...} },  # a library's own state, made on first use
  "cycle":       the cycle running now, or None (see section 5)
}
```

**Data versus actions.** A body does not replace the tree or its top-level keys:
`self["answer"]` is set directly, and other data is changed in place inside its keys.
What the interpreter *does* stays a method: `self.run(text)`,
`self.say(value)`, `self.cycle(name)` (the hook points), and, for a web server,
`self.own_variables(file)`, `self.changed_files()` and `self.reload(path)`.
`self.share`, `self.alias`, `self.lookup`, `self.file_path` and `self.store(name)` are
gone: those are tree keys or library words now. Python stays in the kernel and in
core's words.

## 4. Entries

### 4.1 Declaring one

An entry is declared in a `.def` file with the same shape for every kind: the kind, a
one-word name, and its fields indented one level in. The comment lines above it are
its hover help. The name is its tree key, for example
`kernel["statement"]["comment"]`.

```
// Valid only in its own file.
modifier internal
    hook define end in python
        DEFINITION = self["cycle"]["definition"]
        DEFINITION.visibility = "file"
        DEFINITION.seen_by = lambda file: file == DEFINITION.file

// HTML: the body is the def's value, with A0, A1, ... filled in as escaped text.
language html
    editor html
    does in python
        ...

// Lines starting with A0 are comments, from here to the end of the file.
statement comment
    words comment is A0
    does in def
        set comment marker to A0
```

A statement's words are a field, so its first line is never read as a sentence.
Brackets after a language name mean flags only.

### 4.2 Fields

| Field | Of | Is |
|---|---|---|
| `does in LANGUAGE[FLAGS]` | every kind | what it does, in that language (`def`, `python`, …), one level in; flags as on a definition line |
| `hook CYCLE PHASE in LANGUAGE` | every kind | behavior added to a cycle (section 5); body one level in |
| `words` | a statement | the words it matches, written like a pattern: `comment is A0` |
| `words` | a flag | how it is written in brackets: `cache A0 seconds`; without it, its name |
| `reading` | a statement | `yes` if its `does` runs while lines are read (`check`, `compile`), not at run time; `ahead` if it also only sets how the file is read, so a file's lines it matches are checked before the lines above them run |
| `editor` | a language | VS Code's language id, for coloring and formatting its bodies |
| `replaces` | every kind | the file that declared the entry it replaces, named as `use` names it |

`does` is always written `does in LANGUAGE[FLAGS]`; the language is open. What an
entry acts on is in `self["entry"]`, decided by where its kind stands and when it acts;
there is no `applies to`:

| Kind | Stands | Acts | On |
|---|---|---|---|
| language | at the start of a definition | when the definition runs | `definition`, `template`, `values`, `fill`, `body`, `places` |
| flag | in brackets after the language | when the definition is made, before its pattern is read | `definition`, and the flag's words |
| modifier | in front of a line | after a definition is made, or before the rest of a name line runs | `definition`, or `name` |
| statement | a whole line, by its `words` | when the line is read | its words: `A0`, `A1`, … |

`places` says which arguments of a call were written as a variable, as `x` is in
`increase x by 3`, and not `3` or `x + 1`. The kernel decides nothing with it: a
language that wants its argument name to be that variable links them with
`self["variables"].link(NAME, PLACE)`, and whatever word then sets the name sets
the caller's variable. `def` does that. Python and other adapters receive values.
A loop over a list can name each item itself with
`self["variables"].for_each(NAME, ITEMS, RUN)`, as `for each` does: setting the
name replaces the item.

An entry's `does` in `def` is a list of commands with no subject (`allow only in the
file`), acting on that same `self["entry"]`. The `entry` library holds its Python:
`set arguments to as written`, `set pattern to regex`, `set comment marker to A0`,
`set body to upper-case`, and so on.

No flag or modifier is known to the kernel by name. A definition has three reading
fields, with the kernel's defaults: `read_pattern` (readable patterns), `read_argument`
(read as an expression, for its value) and `seen_by` (every file). `internal` and
`shared` declare `define` hooks instead of reserving a `set` word for visibility or
shared names.

### 4.3 Reading rules

- **Scope.** Where several files define the same phrase, the line's scope says which
  one is read; with none, it is an error, never a silent pick. A scope is a file named
  as `use` names it (used if not yet), or a library folder. A statement's `does` sets
  it in `self["entry"]["scope"]` for the rest of its `does` and the lines under it:
  `in the scope of web/http`, or `in the scope of io/audio, LINE`. A definition's own
  lines are in their own scope.
- **Kept arguments.** `read_argument` may keep an argument as a `Line` — its text and
  the file it was written in (the flag `later`: `set arguments to kept`). The body
  runs it there later, as often as needed (`the value of A0`). The web server keeps
  pages and APIs this way, in def.
- **Coloring.** The editor colors the kind word, the name, field names, a statement's
  `words`, and a `does` body in its language. It also takes keyword colors from the
  entries, so a new modifier or statement is colored wherever it is used.

## 5. Cycles and hooks

An entry can add behavior at fixed points without changing the interpreter. There is
no global hook registry: a hook lives on the entry that declared it, or on the
definition it was applied to.

```
hook CYCLE PHASE in LANGUAGE
    ...body...
```

Declaring a hook does nothing by itself. It becomes active in one of these ways:

- A modifier in front of a line: `watched use part` (a `file` hook), `watched say 1`
  (a `line` hook), `watched def double A0` (a `define` hook around creating it; the
  modifier's other hooks go on the new definition).
- A flag or language written on a definition line, such as `[marked]` or `python`:
  its hooks go on the new definition and run when it runs.
- A statement's own hooks act on its `does`, declared next to them.

For a definition line, `define` hooks run around making the definition; `call`, `body`,
`line` and `scope` hooks are stored on it and run when it runs. That includes its
body's lines and `own_variables`.

| Cycle | Wraps |
|---|---|
| `file` | reading a used file, including `reload` |
| `define` | making a definition, or running a modifier-prefixed name line |
| `call` | a definition call |
| `body` | running its body |
| `scope` | a variable scope: a statement's, or `own_variables` |
| `line` | a statement or expression as it runs |

A cycle runs `start` hooks before the operation, then `end` hooks if it succeeds, or
`error` hooks if it raises. `start` hooks run in application order; `end` and `error`
unwind in reverse. The engine restores variables, answers, entries and scopes in
`finally`, whether or not a hook failed.

`self["cycle"]` is the cycle running now, or `None`:

```
{ "name", "phase", "text", "definition", "variable", "file", "owner",
  "state", "error", "depth" }
```

`file` is what the cycle is about; `owner` is the declaration that supplied the hook,
for example `local_time/timed`. They are different fields and both stay; `self["entry"]`
cannot replace `owner`. `state` is a dict of dicts, one per owner: scratch space for a
hook to pass values to its later phases. Every other cycle field is read-only.

A `define` hook sees the new definition in `self["cycle"]["definition"]`; on a
modifier-prefixed name line it sees the name in `self["entry"]["name"]` and
`self["cycle"]["variable"]`, which tells a name line from a definition line. While a
hook runs, the lines it runs and the definitions it calls do not start new cycles;
the guard stops a hook from recursing into itself. A line hook also runs on lines a
build replays; alias lines a library ran while the build was made are not replayed as
runtime lines.

## 6. Where every item goes

| Today | Kind | Written | Kernel path | Lives in |
|---|---|---|---|---|
| `def X` | language | `def X` | `kernel["language"]["def"]` | the language library (`language/def.def`) |
| `def python X` | language | `python X` | `kernel["language"]["python"]` | the kernel (built in) |
| `def html X`, `css`, `javascript` | language | `html X` | `kernel["language"]["html"]` | the language library (`language html`) |
| `language html` | entry | `language html` with its fields | `kernel["language"]["html"]` | the language library (`language/html.def`) |
| `def as written X` | flag | `def[written] X` | `kernel["flag"]["written"]` | the flag library (`flag/written.def`) |
| `def python as written X` | flag | `python[written] X` | `kernel["flag"]["written"]` | the flag library (`flag/written.def`) |
| `def regex X` | flag | `def[regex] X` | `kernel["flag"]["regex"]` | the flag library (`flag/regex.def`) |
| `shared NAME …` | modifier | `shared NAME …` | `kernel["modifier"]["shared"]` | the modifier library (`modifier/shared.def`), used by core |
| (new) | modifier | `internal def …` | `kernel["modifier"]["internal"]` | the modifier library (`modifier/internal.def`), used by core |
| `use` | statement | as now | `kernel["statement"]["use"]` | the kernel (built in) |
| `comment is`, `argument is`, `indent`, `error`, `` `…` `` | statement | as now | `kernel["statement"][…]` | the statement library (`statement/comment.def`, …) |
| a language's `BODY`, `VAR`, `fill` | what it acts on | `self["entry"]["template"]`, `["values"]`, `["fill"]`, `["body"]` | | |
| `self.share`, `self.variables`, `self.store`, … | the tree | `kernel[…]` | | |

**Built in:** only the language `python` (the Python at the bottom: the def language
and core's words) and the statement `use` (it loads the libraries). Everything else
is one library entry per file in `language/`, `flag/`, `modifier/` and `statement/`;
`core` uses them all first. The guide declares the entries its listings use.

## 7. Compiled runs

`def-lang compile PROGRAM [-o PATH]` reads a program without running it and writes
`build/NAME.defbuild` (plus a JSON manifest of the files it read). The artifact holds
the same kernel state the interpreter builds in memory: definitions, aliases, entries,
file settings and the modes of the definitions' three hooks. Its lines are the program
lines that still have to run. `def-lang run` loads the artifact and replays them through
the same `Execute`, parser and evaluator, in the files they were read from. There is
no second language implementation.

`run` uses a fresh build when there is one; `--compiled` requires one, `--interpreter`
ignores it, and `--debug` reads the sources in debug mode. `check` always reads the
sources. A build is stale when any file it read has changed.

A statement with `reading yes` or `reading ahead` runs while a build is read, because
how the following lines are read depends on it. `in the scope of` says `yes`.
`comment is`, `argument is` and `indent` say `ahead`: they only set how their file is
read, so the interpreter also checks them before the lines above them run, and a wrong
one stops the program before it prints anything. Other statements (`error`,
`` `…` ``, …) and expressions are recorded and run only when the artifact runs. Builds
do not capture runtime values or write back to themselves: edits and generated
definitions change the live snapshot, not the file.

Library-local functions (`written`, `regex`, `later`, `internal`) are kept as hook
modes. Hooks are `Definition` objects, so they travel in the build; compiled Python
bodies, including hooks, are rebuilt from their source when loaded. `file` and `define`
hooks ran when the build was made. `call`, `body`, `line` and `scope` hooks run again
on replayed runtime lines, including lines a modifier prefixed.

## 8. Work plan

| Where | How much |
|---|---|
| **deflang** | the reader (line kinds, entries, `language[flags]`), the kernel tree, the Python API, `check`, the guide (chapters 2, 4, 5, 6 and the appendix) |
| **deflang-lib** | 48 `def python` → `python`; 21 `def python as written` → `python[written]`; 4 `def as written` → `def[written]`; 6 `def html`, 6 `def css`, 2 `def javascript` → `html`, `css`, `javascript`; the 3 `language` lines get their fields; one library per kind, one file per entry |
| **deflang-sample** | the same rewriting in the samples, and the tests |
| **deflang-editor** | reading the new line shapes, `[flags]` and entries; keyword colors from the entries; hover help from their comment lines |

The rewriting of `.def` files is mechanical: a script can do it, and every test,
sample and guide listing must give the same results before and after.

1. **This design**, reviewed.
2. **The new line shapes**: `language[flags] pattern`, entries, `internal def`, with
   the kernel tree behind them, and `shared` and `internal` as entries.
3. **The Python API** on the tree, in place of `self.share`, `self.variables`, ….
4. **`def` and the statements in libraries**: `def` declared in the language library,
   and statements moved into libraries (`use` last: it loads the libraries).
