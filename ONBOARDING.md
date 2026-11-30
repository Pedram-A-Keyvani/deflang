# Your first steps with def-lang

A path for a developer who already knows another language. It uses only the
interpreter (`deflang/`), the libraries (`deflang-lib/`), the samples
(`deflang-sample/`) and the VS Code extension (`deflang-editor/`).

The one idea to keep in mind: **you do not only write instructions, you teach the
interpreter words.** The interpreter itself knows two words, `python` and `use`.
Everything else — `say`, `give`, `is`, `for each`, `written`, `shared`, `def` — is
declared in `.def` files. A program is a small vocabulary plus sentences written in it.

---

## 1. Set up

Needs Python 3.11 or newer; nothing to install for the interpreter itself.

```console
git clone https://github.com/Pedram-A-Keyvani/deflang.git ~/code/deflang
alias def-lang='PYTHONPATH=$HOME/code python3 -m deflang'
```

Put the `alias` line in `~/.bashrc` (or `~/.zshrc`) and open a new terminal.

Libraries live globally by default in `~/.def-lang/libraries`. A program's
`libraries.toml` says which versions it uses; install them once, inside the program's
folder:

```console
cd deflang-sample/hello-world
def-lang install
def-lang run .
```

`def-lang` can also be launched as `python3 -m deflang` from the folder that holds
`deflang`, with `PYTHONPATH` pointing at that folder.

---

## 2. Run something that already works

```console
$ def-lang run deflang-sample/hello-world
Hello world!
```

`deflang-sample/hello-world/main.def` is three lines:

```
use core

say "Hello world!"
```

`use core` uses the everyday vocabulary; `say` then reads as an ordinary sentence.
A program is a folder with a `main.def`.

---

## 3. Write sentences before functions

Create a folder `guess/` with `main.def`:

```
use core

say "A number?"
give n
n > 10 ?
    say "big"
```

```console
$ def-lang run guess
A number?
   n? big
```

Two things to notice:

- An indented line belongs to the line above it and runs only when that line left an
  answer of `True`. This is the def-lang replacement for an `if` block.
- Variables don't follow indentation: `n` is the file's variable, so any line below can
  use it.

Try changing `>` to `<`, then add another question under `say "big"`.

---

## 4. See how a line is read

A line is read once, into a tree of definitions, and only then run. When several
definitions match, the **shape** of the line decides which one wraps the others; only
then does creation order decide.

Put this in a file with `use core`:

```
say "x = " 2 + 3
```

```console
x = 5
```

It is read as `say (("x = " (2 + 3)))`: `say` wraps the joined text, and `+` binds
tightest. Definitions made earlier bind looser (they wrap later ones). This is why
`deflang-lib/core/main.def` uses its topic libraries in a careful order — "loosest
first". Treat the `use` lines in a program the way you'd treat imports that change
operator precedence.

The VS Code extension shows this directly: hover a line to see underlines — solid for
a definition's fixed words, dashed for the parts filling its arguments (`deflang-editor/README.md`).

---

## 5. Your first definition

When a phrase repeats, make it a word. Create `doubled/` with `main.def`:

```
use core

// Twice a number.
// Example: 4 doubled
//          → 8
def A0 doubled
    A0 + A0

say 4 doubled
```

```console
8
```

`A0` is the first argument; whatever stands in its place becomes a value in the body.
A `def` body runs with variables of its own, so each call is independent and a
definition may call itself.

The comment lines above the def are not decoration: the editor shows them on hover,
and `deflang-sample/tests` runs every `// Example:` as a test. Write examples next to
definitions from the start.

A value-definition gives an answer; a command-definition does something. Name them
accordingly:

```
def verdict for A0
    is A0 < 18.5?
        "underweight"
    is A0 between 18.5 and 25?
        "healthy"
    is A0 >= 25?
        "overweight"

say verdict for 22.9
```

```console
healthy
```

---

## 6. Move words into their own file

A folder `two-files/`:

`def/numbers.def`:

```
// Twice a number.
def A0 doubled
    A0 + A0
```

`main.def`:

```
use core
use def/numbers

say 21 doubled
```

```console
42
```

`use def/numbers` reads `def/numbers.def` next to `main.def`. A file runs once, even if
several files use it. `main.def` is the composition root: the order of its `use` lines
is part of the program's meaning.

---

## 7. Loops, and the `written` flag

```
use core

repeat 3 times: say "hi"
```

```console
hi
hi
hi
```

`repeat A0 times : A1` is defined in `deflang-lib/loops/main.def` as a
`python[written]` definition:

```
python[written] repeat A0 times : A1
    for _ in range(number(self.run(A0))):
        self.run(A1)
```

`written` means "give me the words, not their value". The part after the colon is code
to run later, three times, so it must not be read as a value once and then thrown away.
Use `written` only when you need the *words*: code to run later, a name to store under,
or a word list. Everything else should take ordinary values.

Run the next sample with input `3`:

```console
$ printf '3\n' | def-lang run deflang-sample/times-table
   number? 1 x 3 = 3
2 x 3 = 6
...
10 x 3 = 30
```

---

## 8. Check, run, compile

```console
def-lang check guess             # reads the program without running it
def-lang check guess --json      # machine-readable result
def-lang run guess               # uses a fresh build if one exists
def-lang run --interpreter guess # ignore builds, read the sources
def-lang compile guess           # write build/guess.defbuild
def-lang run --compiled guess    # require a fresh build
```

`check` runs statements, entries, definitions and modifiers — the things that build
the language — but does not run ordinary expression lines. So it catches unknown names
and bad patterns without asking questions or printing anything.

Develop with `--interpreter` or plain `run`; compile when the vocabulary is stable. A
build is a snapshot of the language, not a native executable, and goes stale as soon
as one of its source files changes.

The full example tests live in `deflang-sample/`:

```console
cd deflang-sample
python3 -m unittest discover -s tests
```

---

## 9. Next stops

| Stop | What it teaches |
|---|---|
| `deflang-sample/bmi/` | questions inside a definition, two files, verdicts |
| `deflang-sample/black-jack/` | short sentences that read close to English |
| `deflang-sample/website/` | components: one file with HTML, CSS, JavaScript and def-language data; `in the scope of` |
| `deflang-lib/ENTRIES.md` | writing your own languages, flags, modifiers and statements |
| `deflang/README.md` | the full reference: lines, values, patterns, entries, variables, reading rules |
| `deflang/KERNEL-EXTENSIONS.md` | hooks: behavior added at defined points of a definition's life |

When you start extending the language, read `STYLE.md` next: it collects the rules
that keep a vocabulary predictable.

---

## 10. Quick cheat sheet

| Want to | Write |
|---|---|
| print a value | `say A0` |
| ask for a value | `give NAME` |
| branch on a question | `A0 ?` with indented lines below |
| choose a value | `A0 if A1 otherwise A2` |
| repeat | `repeat N times: LINE`, `for each X in LIST: LINE` |
| make a value-word | `def PATTERN` with a body |
| make a low-level word | `python PATTERN` with a Python body |
| keep a word unevaluated | `python[written] PATTERN` |
| hide a helper | `internal def PATTERN` |
| share state | `shared NAME` in one file, `use NAME from FILE` in another |
| resolve a colliding phrase | `in the scope of FILE, LINE` |
