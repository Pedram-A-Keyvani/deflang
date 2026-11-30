# Writing def-lang: a style guide

Conventions for programs and libraries built on `deflang/`, `deflang-lib/`,
`deflang-sample/` and `deflang-editor/`. Read `ONBOARDING.md` first if you have not
written a def-lang program yet.

The goal is a vocabulary whose lines read like sentences and whose meaning is obvious
from the words on the line. Every rule below exists to protect that.

---

## 1. The rules in one page

1. Use the language before extending it; a new word should earn its place.
2. Name **things** so they give a value, **commands** so they do something.
3. Let the shape of a line decide how it is read; protect the order of `use` lines.
4. Take values by default; take words only with `written`.
5. Write `def` bodies first; keep `python` bodies thin and public.
6. Keep state as local as possible: call, then file, then `shared`.
7. One file (and one library) has one job; `main.def` is the composition root.
8. Extend with the smallest entry kind that does the job.
9. Use hooks for cross-cutting behavior, not for business rules.
10. Put `// Example:` next to every non-trivial definition — examples are the tests.

---

## 2. Name definitions as things or commands

A definition named as a thing returns a value and changes nothing. Give it a name that
reads as a noun phrase, so it can sit inside other sentences:

```
// A number twice as large.
// Example: 4 doubled
//          → 8
def A0 doubled
    A0 + A0
```

A definition that does something gets a command name and reads as a sentence on its
own:

```
// Prints the times table of A0.
def times table of A0
    for each n in numbers from 1 to 10: say n " x " A0 " = " n * A0
```

Do not combine the two. A definition that prints and also returns a value cannot be
composed reliably into a larger sentence.

Use fixed words and arguments deliberately. In `repeat A0 times : A1`, the words
`repeat`, `times` and `:` are fixed; `A0` and `A1` are slots. Write spaces around
symbols in a pattern (`A0 + A1`), not in a value (`2+3` still matches). The default
argument prefix is `A`; a file can change it with `argument is X`.

---

## 3. Let shape decide reading; protect `use` order

A line is read once into a tree. The rules, in order, are: brackets, sentences that
start with two or more fixed words, scope, word lists, and finally **creation order** —
an earlier definition wraps a later one.

```
say "x = " 2 + 3
```

This reads as `say (("x = " (2 + 3)))`, so it prints `x = 5`. `say` was made before the
joined-text definitions, which were made before `+`.

Consequences for style:

- Use `core`'s library order as given in `deflang-lib/core/main.def`: loosest first,
  tightest last. Reordering `use` lines can silently change what a sentence means.
- Put your own broad, sentence-like words early and your tight, operator-like words
  late, if both could match the same line.
- Prefer a more specific fixed word over relying on order. A definition with more
  fixed words wins over one whose words are a subset of it.
- When two libraries define the same phrase, say which one you mean; the interpreter
  does not guess:

```
in the scope of web/http, listen on 80
```

- To take over an entry declared in another file, say so explicitly with
  `replaces FILE`. The built-in entries `python` and `use` cannot be replaced.

The editor's hover underlines show the reading of a line: solid for fixed words,
dashed for arguments. Use that while reviewing, not just while writing.

---

## 4. Values by default, words only with `written`

Most definitions should receive **values**: they are read once, are safe to reuse, and
keep the body the same on every call.

`written` (`python[written] …`, `def[written] …`) gives the definition the words as
they were written. Use it only when you really need those words:

| Need | Example |
|---|---|
| code to run later, or more than once | `python[written] repeat A0 times : A1` |
| a name to store a value under | `A0 is A1` |
| a word itself, not its value | a `written` word list |
| an entry's words, such as a comment marker | `words comment is A0` |

Compare (`deflang-lib/ENTRIES.md`):

```
flag raw
    does in def
        set arguments to as written

python[raw] the words of A0
    return A0

say the words of 1 + 2
```

```console
1 + 2
```

Without `raw`, `1 + 2` would be the value `3`. With it, the definition sees the words
`1 + 2` and prints them.

Other flags are similarly narrow: `regex` changes how a pattern is read, and `later`
keeps an argument as a line to run in its original file. Don't reach for them just to
avoid learning the value-based way.

---

## 5. Bodies: `def` first, Python thin

A `def` body is def-lang lines. Each call gets variables of its own on top of the
file's, so recursion and repeated calls don't share temporary values:

```
def A0 plus the rate
    sum is A0 + rate
    sum
```

A `python` body is a thin wrapper over the documented kernel API. It exists to reach a
primitive — `self.run`, `self.run_lines`, `self.say`, `self.own_variables` — or to do a
calculation that is awkward as a sentence:

```
python say A0
    self.say(A0)
```

Rules:

- Keep the public surface: `self[...]` keys and documented methods. Private fields are
  for entry bodies (`modifier`, `flag`, `statement`, `language`) when a new capability
  truly needs one, never for ordinary `python` definitions.
- Do not implement control flow in Python that the `loops`, `questions` and `values`
  libraries already express.
- A Python body gets `A0`, `A1`, … as values (or as words when `written`), plus `self`,
  `a`, `number`, `as_text`, `as_code`, `Code`, `Line` and `DefException`.
- In a body written in another language (`html`, `css`, `javascript`), stay in that
  language; the entry decides how the filled body becomes the definition's value.

---

## 6. Variables: call, file, shared

From smallest scope to largest:

| Scope | Made by | Seen by |
|---|---|---|
| call's own | setting a variable inside a `def` body | that call only |
| file's | setting a variable in a file's lines | that file's lines and definitions |
| shared | `shared NAME` in a file, `use NAME from FILE` elsewhere | the file and every importer |

Prefer the call's own variables. A value-definition that only reads its arguments and
its file's constants behaves like a pure function: same answer every call.

Use `shared` for one variable that really must be common to the whole program:

```
// counter.def
shared visits is 0
```

```
// main.def
use core
use visits from counter

visits is visits + 1
say visits
```

Use `internal` to keep a helper out of other files:

```
internal def A0 halved
    A0 / 2
```

A definition in `helpers.def` can still see its own `internal` helpers when `main.def`
calls it. That is encapsulation in def-lang: per file, not per class.

---

## 7. Files, libraries, and composition

- One file has one job; its top comment says what it is.
- A library is a folder with `library.toml` (`name`, `version`) and `.def` files.
  `use NAME` runs `NAME/main.def`; `use NAME/FILE` runs one file.
- A library's `libraries.toml` lists what it needs; a relative `from` is another folder
  in the same source. Install it once, then rely on `use`.
- `main.def` is the composition root. Its `use` lines are the program's dependency
  declaration *and* its binding-order declaration.
- Split a component by concern, as in `deflang-sample/website/components/bmi.def`: the
  HTML view, its CSS, its JavaScript and the def-language data live in one file, while
  `def/routes.def` collects every address.

---

## 8. Extend with the smallest entry that works

| Need | Use | Shape |
|---|---|---|
| a new word or phrase | a definition | `def A0 doubled`, `python say A0` |
| a new body language | `language` entry | `language loud` + `does in def` + `set body to upper-case` |
| a different way to read arguments or patterns | `flag` | `flag raw` + `set arguments to as written` |
| a whole line the reader should know | `statement` | `words comment is A0`, `reading yes`, `does in …` |
| visibility or metadata | `modifier` | `internal def …`, `shared visits is 0` |
| behavior at a point in the lifecycle | hook field on an entry | `hook call start in python` |

Every entry has the same shape:

```
// What it is — shown on hover, and the first line of its documentation.
KIND NAME
    FIELD VALUE
    does in LANGUAGE
        BODY
```

An entry's `does in def` is written with the words of `deflang-lib/entry` (`set … to …`,
`show`, `stop with`, `run`). Use that instead of Python when it says what you mean.
The full vocabulary is in `deflang-lib/ENTRIES.md`.

---

## 9. Hooks: cross-cutting behavior only

Hooks are the aspect-oriented part of the language. An entry declares them; they run
only where that entry is applied, so activation is visible at the line that causes it.
A `define` hook wraps creating a definition; its `call`, `body`, `line` and `scope`
hooks live on the new definition.

```
// Times a call.
modifier timed
    hook call start in python
        import time
        ME = self["cycle"]["owner"]
        self["cycle"]["state"][ME]["start"] = time.perf_counter()
    hook call end in python
        import time
        ME = self["cycle"]["owner"]
        START = self["cycle"]["state"][ME]["start"]
        self.say(self["cycle"]["text"] + " took " + as_text(time.perf_counter() - START))

timed def work A0
    A0 * 2
```

Good uses: timing, tracing, logging, caching, validation, request-local setup.
Poor uses: the actual work of `work`. If removing the modifier would change the
answer, the behavior belongs in the definition.

Discipline:

- `start` runs before the operation; `end` on success; `error` on failure. Put cleanup
  in `end`/`error`, not in `start`.
- State lives in `self["cycle"]["state"]`, namespaced by `self["cycle"]["owner"]`.
  Two modifiers may both use the key `"start"` without colliding.
- `file` is what the cycle is about; `owner` is which declaration supplied the hook.
  They are not interchangeable.
- A hook's own lines do not start new cycles. Don't build control flow that depends on
  a hook triggering itself.
- Hooks are definitions, so they travel into compiled builds. `file` and `define`
  hooks run while the build is made; the others run when replayed lines run.

---

## 10. Comments, examples, and tests

Comments occupy whole lines starting with `//`. The lines directly above a definition
or entry are its help text: hover and Ctrl+click in the editor show them. Write the
help in one or two sentences, not a restatement of the pattern.

Use the sample test format for concrete cases:

```
// The BMI for a weight in kg and a height in m or cm, to one decimal.
// Example: bmi of 70 and 175
//          → 22.9
def bmi of A0 and A1
    A0 / A1 as meters squared rounded to 1 place
```

`deflang-sample/tests/test_examples.py` runs every `// Example:` and checks the result.
An example is therefore both documentation and a test. Include a boundary or negative
case where it matters.

Do not put a comment after code: `say 1 // note` is not a comment line.

---

## 11. Tooling in the loop

- `def-lang check PROGRAM` — read without running; catches unknown names, missing
  files, bad patterns and Python syntax errors in bodies. Use `--json` in CI.
- `def-lang run --interpreter PROGRAM` — bypass builds while the vocabulary changes.
- `def-lang compile PROGRAM` then `run --compiled PROGRAM` — for a stable program.
- VS Code extension: hover for help, Ctrl+click/F12 for definitions, Find All
  References for a phrase, hover underlines for how a line is read, Format Document
  for layout, and red underlines for errors from `check`.

Formatting never changes meaning: one definition per idea, four spaces per level, no
trailing spaces, no runs of empty lines.

---

## 12. Review checklist

Before calling a change done, ask:

1. Could this be written as a sentence with existing words instead of a new def?
2. Is the new def named as a thing or a command, and does it behave accordingly?
3. Does it take values, and is `written` justified if it does not?
4. Did I add or reorder a `use` line that could change binding order?
5. Could two libraries now define the same phrase without a scope?
6. Is state call-local; if not, is `shared` + `use NAME from FILE` explicit?
7. Is the Python body thin and using only public API?
8. If an entry was added, is it the smallest kind that works, with a help comment?
9. If a hook was added, is it cross-cutting, namespaced by owner, and applied visibly?
10. Does the def have an `// Example:` that passes `python3 -m unittest discover -s tests`?

---

## 13. Anti-patterns

| Avoid | Instead |
|---|---|
| A `python` body that implements the whole feature | `def` sentences; Python only at the primitive edge |
| Private engine fields in ordinary definitions | documented `self[...]` keys and methods |
| `written` used everywhere "just in case" | values by default; `written` for words and deferred code |
| Reordering `use` lines casually | treat order as precedence; loosest first |
| Silent phrase collisions | `in the scope of …`; `replaces FILE` for a deliberate takeover |
| File-level variables used as globals | call-local variables; explicit `shared` when needed |
| A def that prints and returns a value | separate the command from the thing |
| Hooks carrying business logic | hooks for timing, tracing, caching, validation |
| Comments after code | whole-line `//` comments |
| A new word with no example | `// Example:` block next to the definition |
