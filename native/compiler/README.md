# deflang-native

The native compiler of [MACHINE-CODE.md](../../MACHINE-CODE.md): it writes machine
code for a program with Cranelift and links it with the runtime in `runtime/`. The
executable needs only the C library.

## Build

```sh
cargo build --release        # in this folder
def-lang compile --native PROGRAM       # writes build/NAME beside the program
```

Building needs Rust and downloads Cranelift. Linking a program needs the system's
C compiler (`cc`, or `$CC`). `$DEFLANG_NATIVE` names another compiler binary, and
`$DEFLANG_RUNTIME` another runtime library. Tried on x86-64 Linux only.

## What compiles

- calls between `def`s whose bodies are trees (`bodies.py`);
- `+ - * /`, `< > <= >= =`, `say`, `is`, `A0 if A1 otherwise A2`,
  `for each A0 in A1 : A2`, `numbers from A0 to A1`;
- nothing, booleans, whole numbers of 64 bits, floats, texts written in the
  program, and ranges of numbers.

Anything else fails the build and says where. The words above are written again
here, in Rust; `native_compile.py` refuses a library whose Python body of one
differs from the one the runtime follows.

An argument written as a variable is that variable, as in the interpreter: a def
that sets it sets the caller's. The same variable given twice to a def that sets
one of them fails the build.

## Differences from the interpreter

- A whole number beyond 64 bits stops the program with an `OverflowError`. So does
  `/` on two whole numbers when one is beyond 2^53.
- `def`s may call 10,000 deep. The interpreter gives up after about 40, and names
  `language def` in its message.
- `for each` over a text stops the program: texts made while running need memory
  management, which the runtime does not have yet. Nor does it have lists.
- A build that fails says so in other words than the interpreter's error.

## How it works

`native_compile.py` resolves everything that needs the kernel: which definition
each call is, which variables are set where, and how texts and error messages read.
`types.rs` then works out the kinds of value each `def` can get for each
combination of arguments it is called with. Where only one kind is possible, the
code keeps the value in a register and checks nothing. A `def` of one line that
only works on its arguments is written where it is called.

## The frontend's form

Words separated by spaces and newlines; `HEX` is `x` and the UTF-8 bytes in hex.

    texts N        N times: HEX HEX-repr HEX-code (no|int|big|float) BITS-or-NUMBER
    sites N        N times: COUNT, then COUNT times (t HEX | p ARGUMENT)
    functions N    N functions
    FUNCTION       the program's lines
    FUNCTION   =   ARGUMENTS, then for each 0/1 (the def sets it), VARIABLES LINES,
                   then LINES expressions
    expression =   none | bool 0/1 | int N | float BITS | text T | var V
                 | (add|sub|mul|div|lt|gt|le|ge|eq|range) SITE a b
                 | say a | set V a | each SITE V items step | if condition then otherwise
                 | call FUNCTION SITE COUNT, then COUNT expressions

A site is the words of a call, for its error message.
