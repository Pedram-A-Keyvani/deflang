# Memory in compiled programs

Status: proposal. Nothing here is implemented.

A compiled program can only hold values that own no memory: numbers, booleans,
texts written in the program, and ranges. This design adds texts built while the
program runs, lists and tables.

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
- A def borrows its arguments and returns an owned value.
- Values in flight are kept in hidden variables, so that one clean-up block can
  release everything when a line fails.
- Code for `retain` and `release` is written only where types.rs finds a kind that
  needs it. A loop over numbers gets none.
- A value read from a list or table can be of any kind, so tags are checked again
  from there on.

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
- Running out of memory ends the program with a message. It cannot be caught.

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
   and names, errors halfway through a line, and random list programs.
2. In a test mode the runtime counts live objects: none are left at exit.
3. The loop of calls stays at its present time.
4. New benchmarks time building a long list and a long text, against the
   interpreter and a hand-written Rust body.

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

Made: keeping copies, naming does not; an argument written as a variable is that
variable.

Open:

1. **Reference counting.** Recommended.
2. **Shared variables.** Recommended: mark and lock the objects, built together
   with concurrency.
3. **Ranges.** Recommended: two numbers only under `for each`, a list elsewhere.
4. **Setting the item of a loop.** `for each one in shelf : one is 5` sets the name
   `one` and leaves the shelf as it is, although `add 5 to one` changes the item.
   Whether `one` should be the item for `is` too is a question of the language.
