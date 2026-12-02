# The native body interface, version 2

Status: proposal. A test harness with Rust and Go bodies in
[native/](native/README.md) exercises it; there is no native runtime yet.

This is the boundary between the native def-lang runtime and bodies compiled from
any language ([MACHINE-CODE.md](MACHINE-CODE.md)). Version 1 is the Python
kernel's `BodyHost` ([ADAPTERS.md](ADAPTERS.md)). Version 2 is a C ABI: it offers
the same operations, adds explicit contexts and threads, and does not depend on
Python.

## Rules

- Every operation takes an execution context. Nothing is found through the
  current thread.
- Host operations may be called from any thread. One context is used by one
  thread, goroutine or task at a time, which may move between threads.
- Values are immutable. A body changes a variable by setting a new value.
- Text is UTF-8 with a length and no terminator.
- No panic or exception crosses the boundary.

## The header

```c
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#define DL_INTERFACE_VERSION 2

typedef struct dl_context dl_context; /* opaque */
typedef struct dl_object dl_object;   /* opaque: counted by the runtime */
typedef uint64_t dl_phrase;           /* a definition found by dl_host.resolve */

typedef enum {
    DL_NONE, DL_BOOL, DL_INT, DL_FLOAT,
    DL_TEXT, DL_BYTES, DL_CODE, DL_LINE, DL_LIST, DL_TABLE
} dl_kind;

typedef struct {
    uint32_t kind; /* dl_kind */
    uint32_t reserved;
    union {
        int64_t integer; /* DL_INT; DL_BOOL as 0 or 1 */
        double number;   /* DL_FLOAT, always finite */
        dl_object *object;
    } as;
} dl_value;

typedef struct {
    const char *data;
    size_t length;
} dl_text;

typedef enum { DL_OK, DL_ERROR, DL_CANCELLED, DL_UNSUPPORTED } dl_status;

typedef enum { DL_FILE, DL_PROGRAM, DL_LANGUAGE, DL_SOURCE } dl_info;

typedef struct dl_host {
    uint32_t version; /* DL_INTERFACE_VERSION */
    uint32_t size;    /* sizeof(dl_host) of the runtime */

    /* errors: what the last failed operation on this context said; and a body's own */
    dl_status (*error)(dl_context *, dl_value *message);
    void (*fail)(dl_context *, dl_text message);

    /* values */
    void (*retain)(dl_context *, dl_value);
    void (*release)(dl_context *, dl_value);
    dl_status (*make_text)(dl_context *, dl_kind text_or_code, dl_text, dl_value *out);
    dl_status (*make_bytes)(dl_context *, const uint8_t *, size_t, dl_value *out);
    dl_status (*make_line)(dl_context *, dl_text line, dl_text file, dl_value *out);
    dl_status (*make_list)(dl_context *, const dl_value *items, size_t, dl_value *out);
    dl_status (*make_table)(dl_context *, const dl_text *keys, const dl_value *values,
                            size_t, dl_value *out);
    dl_status (*text)(dl_context *, dl_value, dl_text *view); /* text, code, line */
    dl_status (*bytes)(dl_context *, dl_value, dl_text *view);
    dl_status (*line_file)(dl_context *, dl_value, dl_text *view); /* empty: none */
    dl_status (*length)(dl_context *, dl_value list_or_table, size_t *out);
    dl_status (*item)(dl_context *, dl_value list, size_t, dl_value *out);
    dl_status (*entry)(dl_context *, dl_value table, size_t, dl_text *key, dl_value *out);
    dl_status (*ints)(dl_context *, dl_value list, int64_t *into, size_t);
    dl_status (*make_ints)(dl_context *, const int64_t *, size_t, dl_value *out);

    /* contexts and threads */
    dl_status (*fork)(dl_context *, dl_context **child);
    dl_status (*detach)(dl_context *, dl_context **independent);
    void (*close)(dl_context *);
    bool (*cancelled)(dl_context *);

    /* phrases */
    dl_status (*resolve)(dl_context *, uint64_t from_definition, dl_text pattern,
                         dl_phrase *out);
    dl_status (*call)(dl_context *, dl_phrase, size_t, const dl_value *, dl_value *out);
    dl_status (*run)(dl_context *, dl_text line, dl_value *out);
    dl_status (*run_lines)(dl_context *, dl_text lines, dl_value *out);

    /* state and output */
    dl_status (*answer)(dl_context *, dl_value *out);
    dl_status (*set_answer)(dl_context *, dl_value);
    dl_status (*variable)(dl_context *, dl_text name, dl_value *out);
    dl_status (*set_variable)(dl_context *, dl_text name, dl_value);
    dl_status (*say)(dl_context *, dl_value);
    dl_status (*info)(dl_context *, dl_info, dl_value *out);
    dl_status (*cycle)(dl_context *, dl_value *out); /* a table, or none */
    dl_status (*cycle_state)(dl_context *, dl_text name, dl_value *out);
    dl_status (*set_cycle_state)(dl_context *, dl_text name, dl_value);
} dl_host;

typedef dl_status (*dl_body)(const dl_host *, dl_context *,
                             size_t count, const dl_value *arguments, dl_value *result);

typedef struct {
    uint64_t definition; /* the definition's id in the IR */
    dl_body body;
} dl_body_entry;

typedef struct {
    uint32_t version; /* DL_INTERFACE_VERSION the module was built for */
    uint32_t size;    /* sizeof(dl_module) of the module */
    dl_text language;
    size_t count;
    const dl_body_entry *bodies;
    dl_status (*start)(const dl_host *, dl_context *); /* may be null */
    void (*stop)(const dl_host *, dl_context *);       /* may be null */
} dl_module;

/* Each module exports one function named for its language:
 *     const dl_module *dl_module_LANGUAGE(void);
 */
```

## Ownership

| Value | Owner |
|---|---|
| a body's arguments | the runtime; borrowed until the body returns. `retain` to keep one |
| any `out` value of a host operation | the receiver, who must `release` it |
| a value passed into a host operation | still the caller's; the runtime takes its own reference |
| a body's `result` | passes to the runtime. To return an argument, `retain` it first |
| a `dl_text` view | valid while the value it came from is held |
| a `dl_text` passed in | read during the operation only; the runtime copies what it keeps |

`retain` and `release` do nothing for none, booleans, and numbers. Counting is
safe across threads, and a value may be handed to any thread.

The runtime checks every value it receives: floats are finite, booleans 0 or 1, a
kind matches its object, text is UTF-8, and a table has each key once. `ints` asks
for exactly the list's length.

## Errors

An operation that does not return `DL_OK` leaves its `out` values untouched;
`error` gives the message. A body fails by calling `fail` and returning
`DL_ERROR`. It may also pass on `DL_CANCELLED` or `DL_UNSUPPORTED`. Its `result`
counts only with `DL_OK`; the runtime sets it to none before the call. The last
operation's message and what `fail` said are kept apart: an operation's error that
a body handles fails nothing. The runtime adds the source location and the phrase, so that messages match the
reference kernel's. A backend catches its language's panics and exceptions,
including in threads it starts, and turns them into errors where the language
allows it.

## Contexts and threads

A context holds the current variables, answer, scopes, and hook cycle. The one
`start` gets lasts only for `start`. The runtime may call a body from several
threads at once. The `dl_host` table stays valid until the program ends, and the
runtime never unloads a module: a thread may still be returning from it after
closing its context.

| Context | Starts with | Lifetime |
|---|---|---|
| a call's | what the call has | until the body returns |
| `fork` | a copy of the parent's variables and scopes, a fresh answer | closed before the body returns, or the call fails |
| `detach` | the same copy | until closed; may outlive the call |

Setting a variable in a forked or detached context does not change the parent's.
Shared variables are the same everywhere, and each read and write of one is
atomic. Each `say` writes its value whole; the order between threads is not
defined. At program end the runtime waits for detached contexts, then calls each module's
`stop`, where it releases what it still holds. A detached context that called
`fail` before closing is reported, and the program exits with a failure. A fork
left open fails the call; the runtime keeps it rather than free what a thread may
still use.

`cancelled` becomes true when the program is being stopped. Long loops check it
and return `DL_CANCELLED`.

## Calling phrases

`resolve` finds a definition by its pattern, such as `A0 + A1`, as seen from the
file and scope of the body that will call it, named by its definition id. A module
does this in `start`. A phrase that is unknown or
ambiguous is an error before the program's first line. `call` then needs no text
matching.

`run` and `run_lines` read text. They need phrase matching in the runtime, which
comes last in the design; until then they return `DL_UNSUPPORTED`.

## What a backend declares

At build time a language backend states:

- its language, its own version, and the interface version;
- how each body is produced: ahead of time, JIT, or interpreter;
- what to link: objects or libraries, its language's runtime, system libraries;
- the targets it supports, and what its output depends on (compiler version).

It returns every body it was given, or fails the build with the source line.
There is one module per language in a program.

The tables grow only at the end, and `size` lets a newer runtime serve an older
module. Any other change raises the version.

## Signals

The runtime installs its handlers before any language runtime starts, with
`SA_ONSTACK`, which Go requires. A language runtime keeps the handlers it needs for
faults in its own code. Tested so far: an interrupt, with Rust and Go loaded.

## Cost

Each host operation costs a Go body far more than a Rust one: reading 10,000
integers one by one took 605 us in Go and 59 us in Rust, and in bulk 12.5 us and
7.4 us ([native/README.md](native/README.md)). Bodies handle collections in bulk.
Only integers have bulk operations so far; floats and texts need them too, added
at the end of the table.

## Notes by language

- **Rust** (tried): catch panics at each entry and in spawned threads. The panic's
  message goes to stderr unless the backend sets a hook.
- **Go** (tried, 1.27): built with `-buildmode=c-archive` or `c-shared`, which
  needs a C compiler. Calling the table's function pointers needs small C helpers,
  and the module's description is C. The runtime copies what it keeps, so Go
  strings and slices are passed as they are; an array of `dl_text` holds pointers,
  so it is built in C memory. Every goroutine a body starts recovers its panics: one
  nothing recovers ends the program.
- **C#** (not tried): NativeAOT with unmanaged entry points.

## Proving it

A small native harness stands in for the runtime: it implements the table and
loads modules. The same bodies are written in Rust and Go and must pass:

| Test | Shows |
|---|---|
| echo every kind of value, nested | values and ownership |
| keep an argument, release it later | counting; no leak or early free |
| fail, and panic | errors stay inside the boundary |
| say from many threads and goroutines | forked contexts |
| set variables in forks and shared ones | isolation and atomicity |
| detached work that outlives its call | lifetime and exit |
| cancel a long loop | cancellation |
| a module of another version | refusal |
| one program with both modules | two language runtimes together |

Also measure an empty call, and passing 10,000 integers one by one and with
`ints`.

## Decisions needed

1. **Immutable values.** A Python body can change a list in place; a native one
   would set a new list. Recommended: immutable.
2. **Variables in a fork.** Recommended: a copy, as above. Sharing the parent's
   would need locking on every variable.
3. **Detached work at exit.** Recommended: wait for it.
