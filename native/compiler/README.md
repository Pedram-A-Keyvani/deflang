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
- questions, `A0 ?` and `is not ?`, and the lines indented under a line, in the
  program and in `def`s, with the interpreter's rules for how long an answer lasts;
- arithmetic and comparisons (`+ - * /`, `< > <= >= =`), `say`, `is`,
  `A0 if A1 otherwise A2`, `numbers from A0 to A1`;
- `both A0 and A1`, `either A0 or A1`, `not A0`, `rounded`, and
  `rounded to A1 places`;
- `for each` over ranges, lists, tables and texts;
- texts: joining, `length of`, `words of`, upper and lower case, `starts with`,
  `split by`, `without ... at the end`;
- lists: written in the program, `count of`, `first of`, `last of`, `#`,
  `joined with`, `sum of`, `largest of`, `smallest of`, `add`, `remove`,
  `contains`;
- tables: `a new table`, `put`, `at`, `has`, `names of`, `over`;
- input: `give name`, and `give 3 numbers` for a list;
- the lines `argument is`, `comment is` and `indent`, in the program or a
  library: the build reads the file as they say, and nothing is left to run;
- the values: nothing, booleans, whole numbers of 64 bits, floats, texts, lists
  and tables.

Anything else fails the build and says where. The words above are written again
here, in Rust; `native_compile.py` refuses a library whose Python body of one
differs from the one the runtime follows.

Memory is counted and freed as [NATIVE-MEMORY.md](../../NATIVE-MEMORY.md) says.
With `DEFLANG_COUNT_OBJECTS` set, a finished executable reports how many objects
are left.

An argument written as a variable is that variable, as in the interpreter: a def
that sets it sets the caller's. The build fails where an executable could not do
the same:

- the same variable given twice to a def that sets one of them;
- inside a `for each`, a def that sets the loop's name and also gets what the loop
  goes through.

`give` fails the build when the name is more than one word, and with a check on
each item, as in `give 3 numbers positive`.

A variable that only a loop or a line under a line sets may not exist when it is
read. The executable then stops as the interpreter does (`unknown name`), and
`add` makes the list. The build fails where it could not do the same:

- a line the interpreter would read another way without such a variable;
- in a def, such a name, or a list it adds to or removes from first, when the
  program sets a variable by that name: the interpreter's def reaches that one.

## Differences from the interpreter

- A whole number beyond 64 bits stops the program with an `OverflowError`. So does
  `/` on two whole numbers when one is beyond 2^53.
- `def`s may call 10,000 deep. The interpreter gives up after about 40, and names
  `language def` in its message.
- An error shows a list or table given to a def as it is when the error happens,
  not as it was when the def was called.
- `numbers from` refuses to make a list of more than 100,000,000 numbers.
- A build that fails says so in other words than the interpreter's error.
- A setting that is wrong, such as `indent x`, fails the build; the interpreter
  runs the lines before it first.
- Input that is not UTF-8 stops the program with a shorter message.

## How it works

`native_compile.py` resolves everything that needs the kernel: which definition
each call is, which variables are set where, and how texts and error messages read.
`types.rs` then works out the kinds of value each `def` can get for each
combination of arguments it is called with. Where only one kind is possible, the
code keeps the value in a register and checks nothing. A `def` of one line that
only works on its arguments is written where it is called.

## The frontend's form

Words separated by spaces and newlines; `HEX` is `x` and the UTF-8 bytes in hex.

    unprintable N  N times: FIRST LAST, characters Python shows as escapes
    digits N       N times: the zero of a run of decimal digits
    texts N        N times: HEX
    sites N        N times: COUNT, then COUNT times (t HEX | p ARGUMENT)
    functions N    N functions
    FUNCTION       the program's lines
    FUNCTION   =   ARGUMENTS, then for each 0/1 (the def sets it), VARIABLES LINES,
                   then LINES lines
    line       =   expression, then for lines indented under it: under T LINES,
                   then LINES lines (T: the error when it leaves no answer)
    expression =   none | bool 0/1 | int N | float BITS | text T | var V
                 | (add|sub|mul|div|lt|gt|le|ge|eq|range) SITE a b
                 | word NUMBER SITE COUNT, then COUNT expressions
                 | maybe V T (a variable no line may have set; T: the error then)
                 | listed V SITE (a variable, an empty list when no line has set it)
                 | append V 0/1/2 (make the list: no, first, when unset) SITE item
                 | ask V SITE T (the name asked for)
                 | askmany V THEM SITE COUNT T
                 | say a | set V a | each SITE V items step | if condition then otherwise
                 | question a | isnot
                 | call FUNCTION SITE COUNT, then COUNT expressions

`range` stands only where `each` goes through it; words are numbered in
`runtime/src/words.rs`.

A site is the words of a call, for its error message.
