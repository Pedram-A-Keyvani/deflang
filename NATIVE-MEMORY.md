# Memory in compiled programs

Status: the first step is implemented (texts, lists and tables in compiled
programs). Copying later, shared variables and threads are not.

This design covers the values that own memory: texts built while the program runs,
lists and tables.

## The behavior to match

Keeping a list or table keeps a copy of your own. Naming it means that very one.

| Program | Prints |
|---|---|
| `a is [1]`, `b is a`, `add 2 to a`, `say b` | `[1]` |
| `add box to shelf`, `add 2 to box`, `say shelf`, with `box` holding `[1]` | `[[1]]` |
| `add a to a`, `say a`, with `a` holding `[1]` | `[1, [1]]` |
| a def that does `add 9 to A0`, called with `xs` holding `[1]`, then `say xs` | `[1, 9]` |
| a def that does `A0 is A0 + 1`, called with `n` holding 5, then `say n` | `6` |
| `for each one in shelf : add 7 to one` | changes the items on the shelf |
| `for each one in shelf : one is 5` | replaces every item on the shelf with 5 |

The words that keep are `is`, `add ... to`, `put ... in`, `over`, `it becomes` and
`set ... to`. An argument written as a variable is that variable. Numbers and texts
never change.

## Objects

| Value | In the executable |
|---|---|
| none, boolean, whole number, float | in the value itself, as now |
| text | an object that never changes; texts written in the program are never freed |
| list, table | an object that can change; variables, items and names refer to it; a table keeps insertion order |

A value stays three words. For these kinds, `x` points to the object.

## Freeing

| Option | For | Against |
|---|---|---|
| Reference counting (recommended) | memory returns at once; no pauses; the native interface already has `retain` and `release` | compiled code must release on every path |
| Tracing garbage collector | no counting while values are passed around | the code generator must report where every reference is; a collector that works with threads is a large project |
| Free nothing until the program ends | very little work | a long loop or a server runs out of memory |

**No cycles.** A word that keeps a list keeps a copy of it, so no list or table
can come to hold itself, and counting frees everything.

## Copying

The first version copies when a value is kept, as the interpreter does. Delaying
the copy until one side changes would be faster, but names make it harder: an
argument, the item of a `for each` or `it` must change that very object and no
copy of it. Counting names apart from keepers would allow it, later, without
changing what programs do.

## Arguments

Executables already pass an argument written as a variable by reference: a def
that sets it sets the caller's variable. For lists and tables the same rule holds
through the object itself.

## Compiled code

- An expression's result is owned by whoever receives it. A variable holds one
  reference. Setting it releases what it held, after the new value is worked out.
- A def takes over its arguments and releases them when it ends; those it sets go
  back to the caller. Library words only borrow theirs.
- An error ends the program, so nothing is released on the way out of one. Catching
  errors will need that clean-up.
- Code for `retain` and `release` is written only where types.rs finds a kind that
  needs it. A loop over numbers gets none.
- A value read from a list or table can be of any kind, so tags are checked again
  from there on.
- The name of a `for each` over a list keeps track of its item: setting it replaces
  the item, if it is still where it was.

## Ranges

`numbers from A0 to A1` is a list in the language: it can be stored, changed and
shared. It stays two numbers only where `for each` consumes it directly. Anywhere
else the list is built.

## Threads

Executables have no concurrency yet. The representation must not rule it out.

| Case | Rule |
|---|---|
| ordinary objects | belong to one context; plain counts, no locks |
| `fork`, `detach` | the copied variables get copies of their lists and tables; two names for one list stay one list inside the copy |
| a body in Rust or Go | receives values that never change, copied at the boundary, as bodies do today |
| shared variables | an object stored in one is marked shared, with all it holds: atomic counts, and a lock for changes |

Since keeping copies, a shared object is reached only through its shared variable.
Names still reach into it, as when an item of it is passed to a def, so the mark
goes on the objects and not only on the variable.

## Cost

Measured on an Intel i7-10610U with a small Rust program:

| Operation | Time |
|---|---|
| one retain and release, plain count | 2.7 ns |
| the same after checking a "shared" mark | 2.7 ns |
| the same with an atomic count, one thread | 10 ns |
| making and freeing a short text | 71 ns |

Plain counts with a mark cost about a quarter of counting everything atomically.
The numeric loop should not change, since it needs no counting; that is part of
the check below.

## Matching Python

- A text built at run time needs Python's rules for reading it as a number and for
  showing it inside a list. The build writes Python's table of unprintable
  characters into the executable.
- Upper and lower case come from Rust's Unicode tables. A test compares every
  character with Python, and differences are listed or corrected.
- `for each` over a list sees items added during the loop. Over a table, a change
  of size is an error. Over a text it gives its characters.
- An object stays alive while a name refers to it, even when what held it lets go.
- Errors inside words keep Python's messages, such as `list index out of range`.
  Position 0 in `A0 # A1` gives the last item, as it does now.
- Running out of memory ends the program. It cannot be caught.
- One difference is known: an error shows a list or table given to a def as it is
  when the error happens, the interpreter as it was when the def was called.

## First step

| Group | Words |
|---|---|
| texts | joining (`A0 "A1" A2` and its shorter forms), `length of`, `words of`, upper and lower case, `starts with`, `split by`, `without ... at the end` |
| lists | list values written in the program, `count of`, `first of`, `last of`, `#`, `joined with`, `sum of`, `largest of`, `smallest of`, `add`, `remove`, `contains` |
| tables | `a new table`, `put`, `at`, `has`, `names of`, `over` |
| loops | `for each` over lists, tables and texts |

Not in this step: the words in `checks` (`it becomes` changes a list through
hidden state), reading input, shared variables and threads.

## Check

1. The differential test passes on programs for every word above, including copies
   and names, errors halfway through a line, random list programs, and every
   character's upper case, lower case and way of being shown.
2. In a test mode (`DEFLANG_COUNT_OBJECTS=1`) the runtime counts live objects: none
   are left at exit.
3. The numeric programs, whole process, best of 300 runs on the machine above:

   | Program | Before | After |
   |---|---|---|
   | sum of squares, 1,000,000 iterations | 1.94 ms | 1.94 ms |
   | one-line calls, 1,000,000 iterations | 2.30 ms | 2.59 ms |
   | `fibonacci 25` | 1.68 ms | 1.84 ms |

   The loops' machine code did not change, but where it falls in memory changes
   its speed, by up to 15%. Functions now start at multiples of 64 bytes, so that
   code elsewhere cannot move a loop. The previous compiler with the same
   alignment takes 2.61 ms for the one-line calls. The recursive program's code
   differs only in how registers and the stack are used.
4. Building a long list and a long text:

   | Program | Executable | Hand-written Rust | Interpreter |
   |---|---|---|---|
   | add 1,000,000 numbers to a list, then sum them | 31 ms | 2.1 ms | about 25 s (25 us per item at 10,000) |
   | add a letter to a text 20,000 times | 5.5 ms | 7.8 ms | |
   | add a letter to a text 100,000 times | 131 ms | 208 ms | |
   | add a letter to a text 10,000 times | | | 326 ms |

   The list is 15 times the Rust time: an item takes 24 bytes where Rust's takes
   8, and each `add` is a call into the runtime. Each added letter makes a new
   text, in all three.

## Effect on the native interface

No change to the header. Bodies keep receiving values that never change, and so
cannot set a caller's variable through an argument.

One sentence of [NATIVE-INTERFACE.md](NATIVE-INTERFACE.md) is too narrow: it says
a native body would set a new list where a Python body changes one. That holds for
bodies. It cannot express a library word such as `put A0 in A1 at A2`, which gets
the table itself and no variable name. In this step such words are part of the
runtime. How a library declares native words has to settle whether the interface
gains operations that change objects.

## Decisions

- Keeping a list or table keeps a copy; naming it does not. An argument written as
  a variable is that variable.
- Reference counting frees memory.
- Shared variables: their objects are marked and locked, built together with
  concurrency.
- `numbers from` stays two numbers only under `for each`, and is a list elsewhere.
- Setting the name of a `for each` over a list replaces the item.
