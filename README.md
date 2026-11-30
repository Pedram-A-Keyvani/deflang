# def-lang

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

From the repository root, create a virtual environment and install the interpreter:

```console
python3 -m venv .venv
source .venv/bin/activate
python -m pip install ./deflang
```

The `def-lang` command is available while the environment is active. Check it with:

```console
def-lang
```

To run directly from the checkout without installing, run this from the repository
root:

```console
PYTHONPATH=. python3 -m deflang
```

For convenience, define an alias, replacing `PATH_TO_CODE` with the repository root:

```sh
alias def-lang='PYTHONPATH=PATH_TO_CODE python3 -m deflang'
```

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

```console
def-lang run PROGRAM       # run a program folder or .def file
def-lang check PROGRAM     # check it without running it
def-lang compile PROGRAM   # create an optional build
def-lang install           # install libraries listed in libraries.toml
```

To install a library into a shared global folder, add `--global` to its install
command. The default is `~/.def-lang/libraries`. Change it with:

```console
def-lang setup --global-folder PATH
```

## Learn the language

- [ONBOARDING.md](ONBOARDING.md): guided setup, first program and exercises.
- [STYLE.md](STYLE.md): practical conventions for writing def-lang.
- [KERNEL.md](KERNEL.md): interpreter model and Python interface.
- [KERNEL-EXTENSIONS.md](KERNEL-EXTENSIONS.md): extending the interpreter.

Library words and examples are documented in their repositories. Start with the
[core library](https://github.com/Pedram-A-Keyvani/deflang-lib/tree/main/core).
