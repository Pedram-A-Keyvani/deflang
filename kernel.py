"""The kernel: one tree with an entry for every language, flag, modifier and statement,
and everything else the interpreter has. A Python body reads and changes it as self[...]:

    kernel["language"]["html"]     how a body runs (and "flag", "modifier", "statement")
    kernel["definitions"]          every definition, in the order made
    kernel["aliases"]              {phrase: words}: what `X means Y` adds
    kernel["files"][PATH]          a file's "comment", "argument", "indent", "variables",
                                   and "names": the shared variables it uses
    kernel["shared"]               {(FILE, NAME): value}: the shared variables' values
    kernel["variables"]            what the running code sees (see values.Variables)
    kernel["file"]                 the file running now
    kernel["program"]              the program's folder
    kernel["answer"]               the answer the running line can read; an error if none
    kernel["store"]["web"]         a library's own state, made on first use

What the interpreter does stays a method: self.run(text), self.say(value).

Built in are only the language `python` (every `does` is Python) and the statement
`use` (it loads the libraries). The rest is declared in libraries, each kind the same
way: `language def`, `flag written`, `modifier shared`, `statement comment`.

A file declares an entry with its kind and a one-word name, and its fields one level in:

    language html
        editor html
        does
            ...Python...
"""
from dataclasses import dataclass, field
from typing import Optional

from deflang.definition import Definition

KINDS = ("language", "flag", "modifier", "statement")
CYCLES = ("file", "line", "define", "call", "body", "scope")
PHASES = ("start", "end", "error")
# hooks for these cycles live on a definition and run when it runs; `file` and
# `define` belong to the line that reads or creates the thing, so they are passed
# to that operation instead. Nothing is installed just by declaring an entry.
DEFINITION_CYCLES = ("call", "body", "line", "scope")

# what an entry acts on, given to its `does` as self["entry"] (see Execute._do):
#   a language:  "definition" (the one that runs), "template" (its body, the places of its
#                arguments marked), "values", "fill", "body" (filled in; the definition's
#                value when `does` ends), "as written" (its arguments are words), "in place",
#                "argument" (what its argument names start with), "written" (what the names
#                stand for in errors, when the body binds values instead of writing them),
#                "places" (which arguments were written as a variable: {number: place},
#                for self["variables"].link(name, place))
#   a flag:      "definition" (being made, before its pattern is read); and the words
#                in its places, A0, A1, ..., when it is written by `words`
#   a modifier:  "definition" (just made), or "name"
#   a statement: its words, as the arguments of its `does` (A0, A1, ...); "reading" says
#                its `does` runs while lines are read, as in check and compile; with
#                `ahead`, it only sets how the file is read, and is checked before the
#                lines above it run
# A `does` runs where the entry acts: in the variables of the line.

# the fields each kind may have (`does in LANGUAGE`, `hook ...` and `replaces` are every kind's)
FIELDS = {
    "language": {"does", "editor", "hook", "replaces", "adapter"},
    "flag": {"does", "words", "hook", "replaces"},
    "modifier": {"does", "hook", "replaces"},
    "statement": {"does", "words", "hook", "replaces", "reading"},
}

# the keys of the tree that change with what runs; the rest are kept in one dict
RUNNING = ("definitions", "variables", "file", "program", "answer", "mode", "entry", "cycle")
DEFAULT_COMMENT, DEFAULT_ARGUMENT, DEFAULT_INDENT = "//", "A", 4


def new_place() -> dict:
    """A file's place in the kernel, kernel["files"][PATH]: its settings as read so far
    (each file starts with them), its variables, and the shared variables it names."""
    return {"comment": DEFAULT_COMMENT, "argument": DEFAULT_ARGUMENT, "indent": DEFAULT_INDENT,
            "variables": {}, "names": {}}


@dataclass
class Entry:
    kind: str
    name: str
    fields: dict = field(default_factory=dict)  # field -> its text: "editor" -> "html"
    does: Optional[Definition] = None           # its body, in the language `does in` names
    words: Optional[Definition] = None          # a statement's words, as patterns
    file: Optional[object] = None               # the file that declared it; None: built in
    built_in: bool = False
    reading: bool = False                       # a statement that must run while lines are read
    ahead: bool = False                         # one that is checked before the lines above it run
    line: int = 0                               # its line in that file
    reading_does: bool = False                  # while its `does` lines are read
    reading_definition: Optional[Definition] = None  # the body its deeper lines belong to now
    hooks: list = field(default_factory=list)   # cycle hooks declared under this entry
    # the entry of another file it replaces: it takes its place only with `replaces FILE`
    replaced: Optional["Entry"] = None


def built_in() -> dict:
    """The kernel a program starts with (the keys that don't change with what runs)."""
    from collections import defaultdict
    kernel = {kind: {} for kind in KINDS}
    kernel.update(aliases={}, files={}, shared={}, store=defaultdict(dict))
    kernel["language"]["python"] = Entry("language", "python", built_in=True)
    kernel["statement"]["use"] = Entry("statement", "use", built_in=True)
    return kernel
