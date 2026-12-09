# def-lang

> **This is the first def-lang, written in Python.** Current work is in
> [deflang-c](https://github.com/Pedram-A-Keyvani/deflang-c), a compiler written in C.
>
> The install commands below that fetch from `deflang-lib` no longer work: that library was
> replaced, and the Python one is kept only at its git tag `python-library`, in `old/`.

def-lang is a small programming language with readable, phrase-like syntax. You
define words in Python or def-lang, then use them to write programs.

This repository contains the interpreter. The language libraries and examples
are in separate repositories:

- [deflang-lib](https://github.com/Pedram-A-Keyvani/deflang-lib): reusable words
  and libraries.
- [deflang-sample](https://github.com/Pedram-A-Keyvani/deflang-sample): example
  programs and tests.
- [deflang-editor](https://github.com/Pedram-A-Keyvani/deflang-editor): the VS
  Code extension.

## Install

Requires Python 3.11 or newer. Git is needed to install libraries from Git
repositories. Clone this repository, then change into its root:

```console
git clone https://github.com/Pedram-A-Keyvani/deflang.git
cd deflang
```

Install a user-local `def-lang` command from the repository root:

```console
./install.sh
```

The installer adds a launcher to `~/.local/bin`; it runs this checkout directly
with Python and does not use pip or require `python3-venv`:

```console
~/.local/bin/def-lang
~/.local/bin/def-lang explain my-program "2 + 3"
```

If `~/.local/bin` is not on your `PATH`, the installer prints the command to add
it. You can also run the checkout launcher directly without installing:

```console
/path/to/deflang/def-lang
/path/to/deflang/def-lang explain my-program "2 + 3"
```

The `def-lang` commands below assume the installer has added `~/.local/bin` to
your `PATH`, or that you run them from an environment where the command is available.

## Run a program

Create a program folder with a `main.def` file:

```console
mkdir my-program
cd my-program
```

Install the core library from inside that folder:

```console
def-lang install https://github.com/Pedram-A-Keyvani/deflang-lib.git#core
```

Then put this in `main.def`:

```def
use core

say "Hello, world!"
```

Run it from the program folder:

```console
def-lang run .
```

Run it from the parent folder:

```console
def-lang run my-program
```

Installing a library writes its source and version to `libraries.toml`. Project
libraries are copied under `libraries/`; commit `libraries.toml` with your program.

## Common commands

| Command | Example | What it does |
|---|---|---|
| `run` | `def-lang run my-program` | Runs `my-program/main.def`. You can also pass a `.def` file. |
| `check` | `def-lang check my-program` | Reads the program and reports errors without running its ordinary program lines. Add `--json` for JSON output. |
| `explain` | `def-lang explain my-program "2 + 3"` | Shows the expression’s phrase tree, definitions, and argument readings as JSON. |
| `compile` | `def-lang compile my-program` | Writes an optional build to `my-program/build/main.defbuild`. Use `-o PATH` to choose another output path. |
| `install` | `def-lang install https://github.com/Pedram-A-Keyvani/deflang-lib.git#core` | Installs the core library into the current project. With no source argument, installs libraries already listed in `libraries.toml`. |
| `setup` | `def-lang setup --global-folder ~/my-deflang-libraries` | Sets the folder used for globally installed libraries. |

To run a single file, for example, use `def-lang run my-program/main.def`. To
check a file as JSON, use `def-lang check my-program --json`.

To install a library into a shared global folder, add `--global` to its install
command. The default is `~/.def-lang/libraries`. Change it with:

```console
def-lang setup --global-folder PATH
```

`explain` reads the program's definitions and prints JSON showing which phrases
the expression uses, where they were defined, and how their arguments were read.
It also identifies matching statements and modifiers. Like `check`, reading a
program can run statements marked `reading` and other extension code used to
define its language; use it only with trusted program sources.

## Learn the language

- [ONBOARDING.md](ONBOARDING.md): guided setup, first program and exercises.
- [STYLE.md](STYLE.md): practical conventions for writing def-lang.
- [KERNEL.md](KERNEL.md): interpreter model and Python interface.
- [KERNEL-EXTENSIONS.md](KERNEL-EXTENSIONS.md): extending the interpreter.
- [BACKENDS.md](BACKENDS.md): design for compiling def-lang programs to different targets.
- [ADAPTERS.md](ADAPTERS.md): writing and packaging a body-language adapter.

Library words and examples are documented in their repositories. Start with the
[core library](https://github.com/Pedram-A-Keyvani/deflang-lib/tree/main/core).
