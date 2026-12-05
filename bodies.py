"""Lower the bodies of def-language definitions into trees, for a compiler.

A body is read the way `language def` runs it: its arguments are variables of the
call, named A0, A1, ..., and its lines run in order. Each line is parsed now, by the
kernel's own parser, into a tree whose calls name definition ids, so compiled code
needs no phrase matching.

A phrase that keeps its arguments' words (`A0 is A1`, `for each A0 in A1 : A2`)
decides at run time what they mean. The tree keeps the words, and beside them the
tree they read as when run as an expression. A name handed to such a phrase may be
one it sets, so the lines after it, and the words beside it, may read that name.

A body that cannot be lowered says why; it never fails the build.

For a compiler that can fail where the interpreter does, when a line is reached, the
reader can be `partial`: a name nothing sets stays a name, a reading with no value for
every argument is kept, a line that cannot be parsed is {"error": MESSAGE}, and each
line of a body says in "names" which names it was read with.

Trees (JSON): {"literal": VALUE}, {"name": NAME},
{"call": ID, "text": TEXT, "arguments": [ARGUMENT, ...]}, where an argument is a
tree, {"words": TEXT, "tree": TREE or null}, or {"kept": TEXT, "file": FILE or null}.

A body is a list of lines, {"text": TEXT, "tree": TREE}, and a line with lines
indented under it has them in "lines".
"""
import ast
import hashlib
import re
from contextlib import contextmanager

from deflang.definition import SLOT_REGEX
from deflang.exception import DefException
from deflang.tree import Call, Literal, Name
from deflang.values import Line, Variables

_PLAIN_NAME = re.compile(r"[^\W\d]\w*")


class Unsupported(Exception):
    """Why lines are not lowered."""


class LineReader:
    """Reads lines run one after another in one set of variables, as a program's lines
    are, each with the definitions there are when it is read. Calls in its trees name
    what `ids.get(id(definition))` gives. `names_set(definition, words)` gives the names
    a call sets besides a word that is a name itself, which only its compiler knows."""

    def __init__(self, execute, file, ids, value, names_set=None, partial=False):
        self._body = _Body.__new__(_Body)
        self._body.partial = partial
        self._body.execute, self._body.file, self._body.ids, self._body.value = execute, file, ids, value
        self._body.names, self._body.reading, self._body.names_set = set(), set(), names_set

    def read(self, line: str) -> dict:
        """The tree of `line`. Raises Unsupported, saying why."""
        return self._body.read(line)

    @property
    def names(self) -> set:
        """The names the next line is read with."""
        return set(self._body.names)


def lower_bodies(execute, definitions, ids: dict, value, names_set=None, partial=False) -> dict:
    """{id: record} for the def-language definitions among `definitions` ({id: Definition}).
    `ids` maps id(Definition) to its id; `value` makes a literal JSON-compatible;
    `names_set` is as for LineReader; `partial` as above."""
    entry = execute.kernel["language"].get("def")
    if entry is None or entry.does is None:
        return {}
    # a compiler implements one meaning of `language def`: it checks it has that one
    meaning = hashlib.sha256("\n".join(entry.does.lines()).encode("utf-8")).hexdigest()
    found = {}
    for index, definition in definitions.items():
        if definition.language != "def" or not definition.body:
            continue
        try:
            record = {"lines": _Body(execute, definition, ids, value, names_set, partial).lines()}
        except Unsupported as reason:
            record = {"unsupported": reason.args[0]}
        record["language"] = meaning
        found[index] = record
    return found


@contextmanager
def _reading(execute, file, names, acting):
    """Parse as the body's lines are read: in its file, seeing `names`, in no scope."""
    saved = (execute._variables, execute._scope_base, execute._scope_levels, execute._acting,
             execute._entries)
    execute._variables = Variables(file, execute._place(file), execute.kernel["shared"],
                                   own=dict.fromkeys(names))
    execute._scope_base, execute._scope_levels, execute._acting, execute._entries = (), [], acting, []
    try:
        yield
    finally:
        (execute._variables, execute._scope_base, execute._scope_levels, execute._acting,
         execute._entries) = saved


class _Body:
    def __init__(self, execute, definition, ids, value, names_set=None, partial=False):
        self.partial = partial
        if definition.hooks:
            raise Unsupported("it has hooks")
        if not definition.reads_values:
            raise Unsupported("it keeps its arguments' words")
        if definition.in_place:
            raise Unsupported("it runs in the place of an entry")
        self.execute, self.ids, self.value = execute, ids, value
        self.file = definition.file
        self.definition = definition
        prefix = execute._place(definition.file)["argument"]
        self.prefix = prefix
        arguments = len(definition.patterns[0].groupindex)
        if any(len(pattern.groupindex) != arguments for pattern in definition.patterns):
            raise Unsupported("its patterns take different numbers of arguments")
        self.names = {f"{prefix}{number}" for number in range(arguments)}
        self.reading = set()  # the words being read as an expression
        self.names_set = names_set

    def lines(self) -> list:
        found = []
        levels = [found]  # the list a line of each level goes into
        indent = self.definition.indent
        for number, line in enumerate(self.definition.lines()):
            text = SLOT_REGEX.sub(lambda match: self.prefix + match.group(1), line)
            if not text.strip() or text.lstrip().startswith(self.definition.comment):
                continue
            lead = text[:len(text) - len(text.lstrip())]
            width = sum(indent if character == "\t" else 1 for character in lead)
            level = width // indent
            if width % indent or level >= len(levels):
                raise Unsupported(f"line {number + 1} is not indented under the line above it: {text.strip()}")
            names = sorted(self.names)
            try:
                tree = self.read(text.strip())
            except Unsupported as reason:
                raise Unsupported(f"line {number + 1} {reason.args[0]}: {text.strip()}") from None
            record = {"text": text.strip(), "tree": tree}
            if self.partial:
                record["names"] = names
            del levels[level + 1:]
            if level and not levels[level]:
                levels[level - 1][-1]["lines"] = levels[level]
            levels[level].append(record)
            levels.append([])
        if not found:
            raise Unsupported("it has no lines")
        return found

    def read(self, text: str) -> dict:
        """The tree of a line that is an expression."""
        from deflang.execute import _DEFINITION, _ENTRY, _USE

        execute = self.execute
        with _reading(execute, self.file, self.names, False):
            modifiers, rest = execute._modifiers(text)
            if modifiers:
                raise Unsupported("has a modifier")
            if _USE.fullmatch(rest) or any(entry.words is not None and entry.words.matches(rest)
                                           for entry in execute.kernel["statement"].values()):
                raise Unsupported("is a statement")
            definition = _DEFINITION.fullmatch(rest)
            if _ENTRY.fullmatch(rest) or (definition and definition.group(1) in execute.kernel["language"]):
                raise Unsupported("declares something")
            try:
                node = execute._parser.parse(rest)
            except DefException as error:
                if self.partial:
                    return {"error": " ".join(map(str, error.args))}
                raise Unsupported(f"cannot be read ({error})") from None
        return self.tree(node)

    def tree(self, node) -> dict:
        if isinstance(node, Literal):
            if _has_tuple(node.value):
                raise Unsupported(f"has a tuple, which the IR does not tell from a list: {node.value!r}")
            try:
                return {"literal": self.value(node.value)}
            except DefException as error:
                raise Unsupported(f"has a value the IR cannot hold ({error})") from None
        if isinstance(node, Name):
            if node.name not in self.names and not _is_literal(node.name) and not self.partial:
                raise Unsupported(f"reads {node.name!r}, which is no argument or name the body sets")
            return {"name": node.name}
        if node.lost and not self.partial:
            raise Unsupported("has no reading in which every argument is a value")
        index = self.ids.get(id(node.definition))
        if index is None:
            raise Unsupported("calls a definition the IR does not hold")
        words = [argument for argument in node.arguments
                 if isinstance(argument, str) and not isinstance(argument, Line)]
        self.names.update(word for word in words if _PLAIN_NAME.fullmatch(word))
        if self.names_set is not None:
            self.names.update(self.names_set(node.definition, words))
        arguments = []
        for argument in node.arguments:
            if isinstance(argument, Line):
                file = str(argument.file) if argument.file is not None else None
                arguments.append({"kept": str(argument), "file": file})
            elif isinstance(argument, str):
                arguments.append({"words": argument, "tree": self.reading_of(argument)})
            else:
                arguments.append(self.tree(argument))
        return {"call": index, "text": node.text, "arguments": arguments}

    def reading_of(self, words: str):
        """The tree `words` read as when run, or None when they are not an expression."""
        words = words.strip()
        if words in self.reading:  # a phrase that gets all of its own words, like a number word
            return None
        before = set(self.names)
        self.reading.add(words)
        try:
            tree = self.read(words)
            if "error" in tree:
                self.names = before
            return tree
        except Unsupported:
            self.names = before
            return None
        finally:
            self.reading.discard(words)


def reads_the_same(execute, file, text: str, names: set, without: set) -> bool:
    """Whether `text`, and the words it keeps, read the same with `without` of `names`
    not set. The parser reads a line by the variables there are."""
    def shape(node):
        if isinstance(node, Literal):
            return "literal", repr(node.value)
        if isinstance(node, Name):
            return "name", node.name
        return "call", id(node.definition), tuple(
            argument if isinstance(argument, Line) else words(argument) if isinstance(argument, str) else shape(argument)
            for argument in node.arguments)

    def words(text):
        if text.strip() == outer[-1]:  # a phrase that gets all of its own words
            return text
        outer.append(text.strip())
        try:
            return text, shape(execute._parser.parse(text.strip()))
        except DefException as error:
            return text, str(error)
        finally:
            outer.pop()

    found = []
    for known in (names, names - without):
        outer = [None]
        with _reading(execute, file, known, False):
            found.append(words(text))
    return found[0] == found[1]


def _has_tuple(value) -> bool:
    if isinstance(value, dict):
        value = list(value.values())
    if isinstance(value, list):
        return any(map(_has_tuple, value))
    return isinstance(value, tuple)


def _is_literal(text: str) -> bool:
    try:
        ast.literal_eval(text)
    except (ValueError, SyntaxError):
        return False
    return True
