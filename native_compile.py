"""`compile --native`: a program as a native executable, without Python.

This file is the frontend. It reads the program with the kernel, takes the trees of
its lines and of the `def` bodies they call (bodies.py), checks that all of it is
something the native compiler does, and hands that to `deflang-native`
(native/compiler), which writes machine code and links it with the native runtime.

A line the interpreter would stop on, such as one that reads a name nothing sets,
compiles to stopping there with the same message, and the build warns of it.

Anything else fails the build and says where. What can be compiled today: calls
between `def`s, lines indented under questions, the library words in WORDS, whole numbers of 64 bits, floats,
booleans, nothing, texts, lists and tables.
"""
import ast
import functools
import hashlib
import os
import re
import struct
import subprocess
import sys
import tempfile
import unicodedata
from pathlib import Path

from deflang.bodies import LineReader, Unsupported, reads_the_same
from deflang.definition import SLOT_REGEX
from deflang.exception import DefException
from deflang.execute import Execute
from deflang.ir import _value, lower_program
from deflang.values import parse_number

# the Python bodies the runtime implements, as they are written: a library that
# changes one is refused, not silently run with the old meaning
WORDS = {
    "A0 + A1": ("add", ("return number(A0) + number(A1)",)),
    "A0 - A1": ("sub", ("return number(A0) - number(A1)",)),
    "A0 * A1": ("mul", ("return number(A0) * number(A1)",)),
    "A0 / A1": ("div", ("return number(number(A0) / number(A1))",)),
    "A0 < A1": ("lt", ("return number(A0) < number(A1)",)),
    "A0 > A1": ("gt", ("return number(A0) > number(A1)",)),
    "A0 <= A1": ("le", ("return number(A0) <= number(A1)",)),
    "A0 >= A1": ("ge", ("return number(A0) >= number(A1)",)),
    "A0 = A1": ("eq", ("try:", "    return number(A0) == number(A1)",
                       "except DefException:", "    return A0 == A1")),
    "numbers from A0 to A1": ("numbers", ("START, END = number(A0), number(A1)",
                                        "STEP = 1 if END >= START else -1",
                                        "return list(range(START, END + STEP, STEP))")),
    "say A0": ("say", ("self.say(A0)",)),
    # questions
    "A0 ?": ("question", ('self["answer"] = bool(A0)',)),
    "is not ?": ("is not", ('self["answer"] = not self["answer"]',)),
    "A0 is A1": ("set", ('self["variables"][A0] = kept(self.run(A1))',)),
    "A0 if A1 otherwise A2": ("if", ("return self.run(A0) if self.run(A1) else self.run(A2)",)),
    "for each A0 in A1 : A2": ("each", (
        "ITEMS = self.run(A1)",
        "if isinstance(ITEMS, list):",
        "    # the name is each item of the list: setting it replaces the item",
        '    self["variables"].for_each(A0, ITEMS, lambda: self.run(A2))',
        "    return None",
        "for ITEM in ITEMS:",
        '    self["variables"][A0] = ITEM',
        "    self.run(A2)")),
    "A0 means A1": ("means", ('self["aliases"][A0] = A1',)),
    # lists
    "count of A0": ("count", ("return len(A0)",)),
    "first of A0": ("first", ("return A0[0]",)),
    "last of A0": ("last", ("return A0[-1]",)),
    "largest of A0": ("largest", ("return max(number(item) for item in A0)",)),
    "smallest of A0": ("smallest", ("return min(number(item) for item in A0)",)),
    "sum of A0": ("sum", ("return sum(number(item) for item in A0)",)),
    "A0 joined with A1": ("joined", ("return str(A1).join(as_text(item) for item in A0)",)),
    "A0 # A1": ("item", ("return A0[number(A1) - 1]",)),
    "A0 contains A1": ("contains", ("return A1 in A0",)),
    "add A0 to A1": ("add to", ("VALUE = kept(self.run(A0))  # before the list is made or changed",
                                'self["variables"].setdefault(A1, []).append(VALUE)')),
    "remove A0 from A1": ("remove", ("VALUE = self.run(A0)",
                                     'if VALUE not in self["variables"].get(A1, []):',
                                     '    raise DefException(as_text(VALUE) + " is not in " + A1)',
                                     'self["variables"][A1].remove(VALUE)')),
    "A0 rounded": ("rounded", ("return round(number(A0))",)),
    "A0 rounded to A1 places": ("rounded to", ("return number(round(number(A0), number(A1)))",)),
    # logic
    "both A0 and A1": ("both", ("return bool(A0) and bool(A1)",)),
    "either A0 or A1": ("either", ("return bool(A0) or bool(A1)",)),
    "not A0": ("not", ("return not A0",)),
    # tables
    "a new table": ("new table", ("return {}",)),
    "put A0 in A1 at A2": ("put", ("A1[as_text(A2)] = kept(A0)",)),
    "A0 at A1": ("at", ("return A0.get(as_text(A1))",)),
    "A0 has A1": ("has", ("return as_text(A1) in A0",)),
    "names of A0": ("names", ("return list(A0)",)),
    "A0 over A1": ("over", ("return kept({**A1, **A0})",)),
    # texts
    "length of A0": ("count", ("return len(A0)",)),
    "words of A0": ("words", ("return str(A0).split()",)),
    "A0 in upper case": ("upper", ("return str(A0).upper()",)),
    "A0 in lower case": ("lower", ("return str(A0).lower()",)),
    "A0 starts with A1": ("starts", ("return as_text(A0).startswith(as_text(A1))",)),
    "A0 split by A1": ("split", ("return [PART.strip() for PART in as_text(A0).split(as_text(A1))]",)),
    "A0 without A1 at the end": ("without", ("TEXT, END = as_text(A0), as_text(A1)",
                                             "while END and TEXT.endswith(END):",
                                             "    TEXT = TEXT[:-len(END)]",
                                             "return TEXT")),
    'A0 "A1" A2': ("join", ('return "".join(as_text(value) for value in a)',)),
    # input
    "give A0": ("give", (
        "WORDS = A0.split(None, 2)",
        "if len(WORDS) >= 2 and parse_number(WORDS[0]) is not None:",
        "    COUNT, NAME = parse_number(WORDS[0]), WORDS[1]",
        "    ITEMS = []",
        "    for i in range(COUNT):",
        '        INPUT = input(f"   {NAME} {i + 1}? ").strip()',
        "        ITEMS.append(INPUT if parse_number(INPUT) is None else parse_number(INPUT))",
        '    self["variables"][NAME] = ITEMS',
        '    self["variables"]["them"] = ITEMS',
        "    if len(WORDS) == 3:",
        '        self.run(NAME + " each of them is " + WORDS[2])',
        "    return None",
        'INPUT = input(f"   {A0}? ").strip()',
        'self["variables"][A0] = INPUT if parse_number(INPUT) is None else parse_number(INPUT)')),
}
# the words the runtime does, numbered as it numbers them
NUMBERS = {"numbers": 10, "count": 12, "first": 13, "last": 14, "largest": 15, "smallest": 16, "sum": 17,
           "joined": 18, "item": 19, "contains": 20, "new table": 21, "put": 22, "at": 23, "has": 24,
           "names": 25, "over": 26, "words": 27, "upper": 28, "lower": 29, "starts": 30, "split": 31,
           "without": 32, "join": 33, "remove": 35, "list": 36, "ask": 37, "ask many": 38,
           "both": 39, "either": 40, "not": 41, "rounded": 42, "rounded to": 43}
WRITTEN = {"set", "if", "each", "means", "add to", "remove", "give"}  # these get their words, not values
# sha-256 of the `does` of `language def` that the compiler implements
DEF_LANGUAGE = "8b76ea97f8266f018d8a04a798ad21d085831c8a41d370008302b6f6f95eebfe"
# the statements that only set how their file is read, with what they do: the build has
# done it, so nothing is left for the executable
SETTINGS = {"argument": "set argument name to A0", "comment": "set comment marker to A0",
            "indent": "set indent to A0"}
_NAME = re.compile(r"[^\W\d]\w*")
_SMALLEST, _LARGEST = -2 ** 63, 2 ** 63 - 1


def compiler() -> Path:
    """The native compiler: $DEFLANG_NATIVE, or the one built beside the kernel."""
    given = os.environ.get("DEFLANG_NATIVE")
    path = Path(given) if given else Path(__file__).parent / "native" / "compiler" / "target" / "release" / "deflang-native"
    if not path.is_file():
        raise DefException(f"no native compiler at {path}: build it with `cargo build --release` "
                           f"in {Path(__file__).parent / 'native' / 'compiler'}")
    return path


def compile_native(program: Path, output: Path) -> Path:
    """Write `program` (a .def file) as the executable `output`."""
    source = translate(program)
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="deflang-native-") as folder:
        given = Path(folder) / "program.txt"
        given.write_text(source)
        done = subprocess.run([str(compiler()), str(given), str(output)], capture_output=True, text=True)
    if done.returncode:
        raise DefException(f"the native compiler failed: {done.stderr.strip()}")
    return output


def translate(program: Path) -> str:
    """The program in the form deflang-native reads (native/compiler/README.md)."""
    program = program.resolve()
    if not program.is_file():
        raise DefException(f"no program {program}")
    execute = Execute(output=lambda value: None)
    execute.program_dir = program.parent
    execute.compiling = True
    seen = _Seen(execute)
    reader = LineReader(execute, None, seen, _value, _names_set, partial=True)
    own, applied = [], 0  # own: the program's lines to run, nested as in the IR
    levels = [own]  # the list a line of each level goes into
    for number, line in enumerate(program.read_text().splitlines(), start=1):
        execute._line_number = number
        try:
            execute.run(line)
        except DefException:
            if not _unreadable(execute, line):
                raise
            # the program stops when it gets here; the lines under it are read too
            level = execute._level(execute._expand_tabs(line))
            del execute._answers[level:]
            execute._answers.append(True)
            execute.compiled_lines.append(("run", line, None, number))
        # what a build would replay: a library's lines now (they may only change how
        # the lines after them read), the program's own as the executable's lines
        for kind, text, file, at in execute.compiled_lines[applied:]:
            if kind != "run":
                continue
            if file is None:
                where = f"{program.name}:{number}"
                if _setting(execute, line.strip()):
                    continue
                level = execute._level(execute._expand_tabs(line))
                if level >= len(levels):
                    raise DefException(f"{where}: not compiled yet: a line not indented under "
                                       f"the line above it: {line.strip()}")
                try:
                    names = reader.names
                    read = {"where": where, "text": line.strip(), "names": names, "tree": reader.read(line.strip())}
                    del levels[level + 1:]
                    if level and not levels[level]:
                        levels[level - 1][-1]["lines"] = levels[level]
                    levels[level].append(read)
                    levels.append([])
                except Unsupported as reason:
                    raise DefException(f"{where}: not compiled yet: this line {reason.args[0]}") from None
            else:
                _apply(execute, file, text, at)
        applied = len(execute.compiled_lines)
    return _Program(execute, program, seen.found).write(own)


class _Seen:
    """Names the definitions the program's lines call, as they are met."""

    def __init__(self, execute):
        self.execute, self.found = execute, {}

    def get(self, key):
        if key not in self.found:
            self.found[key] = next((d for d in self.execute.definitions if id(d) == key), None)
        return key if self.found[key] is not None else None


def _unreadable(execute, line: str) -> bool:
    """Whether `line` is a line of the program that only fails to be read: an expression
    the interpreter would stop on when it got there."""
    from deflang.execute import _DEFINITION, _ENTRY, _USE

    text = line.strip()
    if not text or execute._current_def is not None and line[:1].isspace() or execute._current_entry is not None:
        return False
    try:
        if execute._level(execute._expand_tabs(line)) > len(execute._answers):
            return False  # indented under no line
        modifiers, rest = execute._modifiers(text)
        if modifiers or _USE.fullmatch(rest) or _ENTRY.fullmatch(rest):
            return False
        if (found := _DEFINITION.fullmatch(rest)) and found.group(1) in execute.kernel["language"]:
            return False
        if any(entry.words is not None and entry.words.matches(rest) for entry in execute.kernel["statement"].values()):
            return False
    except DefException:
        return False
    try:
        execute._parser.parse(rest)
    except DefException:
        return True
    return False


def _apply(execute, file: Path, text: str, number: int):
    """Run a library's top-level line now, if it only says what words mean; one that
    only sets how the file is read has been done."""
    if not text.strip() or _setting(execute, text.strip()):
        return
    try:
        node = execute._parser.parse(text.strip())
        definition = node.definition
    except (AttributeError, DefException):
        definition = None
    if definition is None or _word(definition) != "means":
        raise DefException(f"{file}:{number}: not compiled yet: a library line that runs: {text.strip()}")
    node.evaluate(execute)


def _setting(execute, line: str) -> bool:
    """Whether `line` is one of SETTINGS, as the library writes it."""
    for name, does in SETTINGS.items():
        entry = execute.kernel["statement"].get(name)
        if entry is None or entry.words is None or not entry.words.matches(line):
            continue
        body = [text.strip() for text in entry.does.lines() if text.strip()] if entry.reading and entry.does else []
        return [SLOT_REGEX.sub(r"A\1", text) for text in body] == [does]
    return False


# what a C body can say it is given, and also what it gives
_TAKEN = {"value", "int", "bool", "float", "text", "list", "table", "T",
          "list of int", "list of text", "list of T", "table of T"}
_GIVEN = _TAKEN | {"new list", "new table"}
_SIGNATURE = re.compile(r"given (?P<taken>.+?)(?:, gives (?P<gives>.+?)(?P<nothing> or nothing)?|(?P<fails>, fails))?")


def _c_back_end() -> bool:
    return os.environ.get("DEFLANG_BACKEND") == "c"


def _c_word(definition):
    """The C body under a word, for the back end that writes C."""
    body = getattr(definition, "native", None)
    if body is None or not _c_back_end() or definition.hooks or definition.argument_mode == "written":
        return None
    return body


def _c_versions(definition) -> list:
    """A C body's versions: what each is given and gives, and its C lines."""
    found, where = [], f"the C body of `{definition.source}`"
    count = len(definition.patterns[0].groupindex)
    for line in _c_word(definition).lines():
        if line.startswith("given "):
            match = _SIGNATURE.fullmatch(line.rstrip())
            taken = match and ([] if match["taken"] == "nothing" else match["taken"].split(", "))
            if match is None or len(taken) != count or not set(taken) <= _TAKEN \
                    or match["gives"] is not None and match["gives"] not in _GIVEN:
                raise DefException(f"{where}: this does not say what {count} values it is given "
                                   f"and what it gives: {line}")
            gives = "fails" if match["fails"] else match["gives"] or "nothing"
            found.append((taken, gives, bool(match["nothing"]), []))
        elif line.strip():
            if not found:
                raise DefException(f"{where}: it starts with a line `given ...`")
            found[-1][3].append(SLOT_REGEX.sub(r"A\1", line))
    if not found:
        raise DefException(f"{where}: it has no line `given ...`")
    return found


def _word(definition):
    """The native word a definition is, or None."""
    if _c_word(definition) is not None:
        return "library"
    known = WORDS.get(definition.source)
    if known is None or definition.language != "python" or definition.hooks:
        return None
    op, body = known
    lines = tuple(re.sub(r"a\[(\d)\]", r"A\1", line.rstrip()) for line in definition.lines() if line.strip())
    if lines != body or (definition.argument_mode == "written") != (op in WRITTEN):
        return None
    return op


def _several(words: str):
    """(count, name, check) when `give`'s words ask for several values, or None."""
    parts = words.split(None, 2)
    count = parse_number(parts[0]) if len(parts) >= 2 else None
    if count is None:
        return None
    return count, parts[1], parts[2] if len(parts) == 3 else None


def _names_set(definition, words: list):
    """The names a call to a native word sets from inside its words."""
    several = _several(words[0]) if words and _word(definition) == "give" else None
    if several is None:
        return ()
    return ("them", several[1]) if _NAME.fullmatch(several[1]) else ("them",)


def _hex(text: str) -> str:
    return "x" + text.encode("utf-8").hex()


class _Program:
    def __init__(self, execute, program: Path, called_by_lines: dict):
        self.execute, self.program = execute, program
        self.warnings = []
        ir = lower_program(execute, _names_set, partial=True)
        records = ir["definition_records"]
        # the calls in a def's tree name definitions by their IR ids
        self.of_bodies = dict(zip(ir["program_definitions"], execute.definitions))
        self.of_lines = called_by_lines
        self.bodies = {id(definition): records[index].get("tree") for index, definition in self.of_bodies.items()}
        self.library = {}  # id(definition) -> (index, definition) of the words with a C body
        self.texts = {}  # text -> index
        self.sites = {}  # segments -> index
        self.functions = {}  # id(definition) -> function index
        self.waiting = []

    def write(self, lines: list) -> str:
        main = self.main = _Function(self, self.of_lines, None, self.program.name, [])
        main_code = main.block(lines)
        functions = []  # (the _Function, its lines)
        while len(functions) < len(self.waiting):
            functions.append(self._function(*self.waiting[len(functions)]))
        _follow_writes(main, [function for function, _ in functions])
        out = [_python_tables(), "texts", str(len(self.texts))]
        out += [_hex(text) for text in self.texts]
        out += ["sites", str(len(self.sites))]
        for segments in self.sites:
            out.append(" ".join([str(len(segments))] + [
                f"p {part}" if isinstance(part, int) else f"t {_hex(part)}" for part in segments]))
        if self.library:
            out += ["cwords", str(len(self.library))]
            for _, definition in sorted(self.library.values(), key=lambda found: found[0]):
                versions = _c_versions(definition)
                out.append(f"{_hex(definition.source)} {len(versions)}")
                for taken, gives, nothing, code in versions:
                    kinds = [kind.replace(" ", "-") for kind in taken]
                    out.append(" ".join([str(len(kinds))] + kinds + [gives.replace(" ", "-"), "1" if nothing else "0",
                                                                     _hex("\n".join(code))]))
        out += ["functions", str(len(functions))] + [function.code(code) for function, code in functions]
        out.append(main.code(main_code))
        for warning in self.warnings:
            print(warning, file=sys.stderr)
        return "\n".join(out) + "\n"

    def function(self, definition, where: str) -> int:
        """The function of a def, to be written."""
        if id(definition) not in self.functions:
            self.functions[id(definition)] = len(self.waiting)
            self.waiting.append((definition, where))
        return self.functions[id(definition)]

    def _function(self, definition, where: str) -> tuple:
        name = f"`{definition.source}`" + (f" ({definition.file})" if definition.file else "")
        body = self.bodies.get(id(definition))
        if body is None or "unsupported" in body:
            reason = body["unsupported"] if body else "it has no body"
            raise DefException(f"{where}: not compiled yet: {name}: {reason}")
        if body["language"] != DEF_LANGUAGE:
            raise DefException(f"{where}: this compiler does not know this `language def`")
        prefix = self.execute._place(definition.file)["argument"]
        parameters = [f"{prefix}{n}" for n in range(len(definition.patterns[0].groupindex))]
        function = _Function(self, self.of_bodies, definition.file, name, parameters)
        return function, function.block(body["lines"])

    def text(self, text: str) -> int:
        return self.texts.setdefault(text, len(self.texts))


def _follow_writes(main, functions: list):
    """Which arguments each function sets, itself or through a def it hands them to:
    an argument written as a variable is that variable, so the caller's is set too."""
    changed = True
    while changed:
        changed = False
        for function in functions:
            for called, slots, *_ in function.calls:
                for position in functions[called].writes:
                    slot = slots[position]
                    if slot is not None and slot < len(function.parameters) and slot not in function.writes:
                        function.writes.add(slot)
                        changed = True
    for function in [main, *functions]:
        for called, slots, where, mentioned, loops in function.calls:
            for position in functions[called].writes:
                slot = slots[position]
                if slot is None:
                    continue
                if slots.count(slot) > 1:
                    function.fail(where, "one variable given twice to a def that sets it")
                # the item would be replaced only when the def ends, not as it sets it
                others = set().union(*mentioned[:position], *mentioned[position + 1:])
                if any(slot == name and items & others for name, items in loops):
                    function.fail(where, "a def that sets a loop's name is also given what the loop goes through")


@functools.cache
def _python_tables() -> str:
    """What the runtime takes from this Python to print and read texts as it does:
    the ranges of characters repr writes as escapes, and where each run of decimal
    digits starts."""
    unprintable, zeros = [], []
    for code in range(0x80, 0x110000):
        character = chr(code)
        if not character.isprintable():
            if unprintable and unprintable[-1][1] == code - 1:
                unprintable[-1][1] = code
            else:
                unprintable.append([code, code])
        elif unicodedata.decimal(character, None) == 0:
            zeros.append(code)
    return " ".join(["unprintable", str(len(unprintable))] + [f"{first} {last}" for first, last in unprintable]
                    + ["digits", str(len(zeros))] + [str(zero) for zero in zeros])


def _variables(expression: str) -> set:
    """The variables a written expression reads."""
    return {int(number) for number in re.findall(r"\b(?:var|maybe) (\d+)", expression)}


def _variable(expression: str):
    """The variable an argument is written as, or None."""
    found = re.fullmatch(r"var (\d+)|maybe (\d+) \d+", expression)
    return int(found.group(1) or found.group(2)) if found else None


def _is_literal(name: str) -> bool:
    try:
        ast.literal_eval(name)
    except (ValueError, SyntaxError):
        return False
    return True


def _bits(number: float) -> int:
    return struct.unpack("<q", struct.pack("<d", number))[0]


class _Function:
    """One function's variables: which names are set for certain where."""

    def __init__(self, program: _Program, definitions: dict, file, name: str, parameters: list):
        self.program, self.name, self.parameters = program, name, parameters
        self.file = file
        self.definitions = definitions  # what the calls in its trees name
        self.shared = program.execute._place(file)["names"]
        self.slots = {parameter: n for n, parameter in enumerate(parameters)}
        self.set = set(parameters)  # set on every way here
        self.maybe = set(parameters)  # set on some way here
        self.writes = set()  # the parameters it sets
        # (function, for each argument its variable or None, where, the variables each
        # argument reads, the loops around: (name, the variables its items read))
        self.calls = []
        self.loops = []

    def block(self, lines: list) -> list:
        """The lines of one level, each written with the lines under it."""
        found = []
        for line in lines:
            where = line.get("where", self.name)
            # what it was read with, though the interpreter may not have it: a name no line
            # has set for certain
            read_with = set(line["names"]) | self.maybe
            missing = read_with - self.set
            written = self.expression(line["tree"], where)
            self.reads_alike(line["text"], read_with, missing, where)
            if "lines" in line:
                before = set(self.set)
                under = self.block(line["lines"])
                self.set = before  # they may not run: nothing may count on what they set
                # the interpreter's error when the line above left no answer
                message = f"indented line, but the line above it left no answer: {line['lines'][0]['text']}"
                written = " ".join([written, "under", str(self.program.text(message)), str(len(under))] + under)
            found.append(written)
        return found

    def reads_alike(self, text: str, read_with: set, missing: set, where: str):
        """The interpreter reads a line by the variables there are. Refuse a line it
        would read another way when one of `missing` is not set."""
        named = {name for name in missing if re.search(rf"(?<!\w){re.escape(name)}(?!\w)", text)}
        for without in [named, *({name} for name in named)] if named else []:
            if not reads_the_same(self.program.execute, self.file, text, read_with, without):
                self.fail(where, f"this line reads another way when {', '.join(map(repr, sorted(without)))} "
                                 f"is not set: {text}")

    def own(self, name: str, where: str):
        """A def reaches the program's variables when it has none of its own by a name,
        which an executable's does not: refuse a name both could mean."""
        main = self.program.main
        if self is not main and self.file is None and name in main.maybe:
            self.fail(where, f"{name!r} may mean the program's variable: set it in the def first")

    def code(self, lines: list) -> str:
        writes = ["1" if number in self.writes else "0" for number in range(len(self.parameters))]
        return " ".join([str(len(self.parameters))] + writes + [str(len(self.slots)), str(len(lines))] + lines)

    def fail(self, where: str, why: str):
        raise DefException(f"{where}: not compiled yet: {why}")

    def site(self, text: str) -> int:
        """A call's text as an error shows it: the words written for this function's
        arguments are filled in when it happens (Execute._display_text)."""
        segments = [text]
        if self.parameters:
            alternatives = "|".join(sorted(map(re.escape, self.parameters), key=len, reverse=True))
            pattern = re.compile(r'(?P<quote>"(?:\\.|[^"\\])*")|(?<!\w)(?P<name>' + alternatives + r')(?!\w)')
            segments, last = [], 0
            for match in pattern.finditer(text):
                if match.group("name"):
                    segments += [text[last:match.start()], self.parameters.index(match.group("name"))]
                    last = match.end()
            segments.append(text[last:])
        return self.program.sites.setdefault(tuple(segments), len(self.program.sites))

    def literal(self, value, where: str) -> str:
        if value is None:
            return "none"
        if isinstance(value, bool):
            return f"bool {int(value)}"
        if isinstance(value, int):
            if not _SMALLEST <= value <= _LARGEST:
                self.fail(where, f"{value} does not fit in 64 bits")
            return f"int {value}"
        if isinstance(value, float):
            return f"float {_bits(value)}"
        if isinstance(value, str):
            return f"text {self.program.text(value)}"
        if isinstance(value, list):  # a list of its own each time it is evaluated
            return self.word("list", self.site(""), [self.literal(item, where) for item in value])
        self.fail(where, f"a {type(value).__name__} value: {value!r}")

    def stops(self, message: str, where: str, written: bool = True) -> str:
        """The line stops the program with `message` when it is reached; `written`, the
        names of this function's arguments in it show their values."""
        self.program.warnings.append(f"{where}: warning: the program stops if it gets here: {message}")
        site = self.site(message) if written else self.program.sites.setdefault((message,), len(self.program.sites))
        return f"fail {site}"

    def expression(self, node: dict, where: str) -> str:
        if "error" in node:
            return self.stops(node["error"], where)
        if "literal" in node:
            value = node["literal"]
            if isinstance(value, dict):
                self.fail(where, "a value of a kind the compiler does not have")
            return self.literal(value, where)
        if "name" in node:
            return self.read(node["name"], where)
        definition = self.definitions[node["call"]]
        arguments = node["arguments"]
        if definition.language == "def":
            values = [self.value(argument, where) for argument in arguments]
            function = self.program.function(definition, where)
            self.calls.append((function, [_variable(value) for value in values], where,
                               [_variables(value) for value in values], tuple(self.loops)))
            return " ".join(["call", str(function), str(self.site(node["text"])), str(len(values))] + values)
        op = _word(definition)
        if op is None or op == "means":
            self.fail(where, f"the word `{definition.source}`"
                             + (f" of {definition.file}" if definition.file else ""))
        if op == "set":
            name, words = arguments
            value = self.words(words, where)
            return f"set {self.write(name['words'], where)} {value}"
        if op == "if":
            then, condition, otherwise = arguments
            condition = self.words(condition, where)
            before, seen = set(self.set), set(self.maybe)
            then = self.words(then, where)
            after_then, seen_then = self.set, self.maybe
            self.set, self.maybe = set(before), set(seen)
            otherwise = self.words(otherwise, where)
            self.set &= after_then
            self.maybe |= seen_then
            return f"if {condition} {then} {otherwise}"
        if op == "each":
            name, items, step = arguments
            items = self.words(items, where)
            if items.startswith(f"word {NUMBERS['numbers']} "):  # gone through, it stays two numbers
                _, _, site, _, ends = items.split(" ", 4)
                items = f"range {site} {ends}"
            before = set(self.set)
            # a second round sees what the first set: nothing may count on it, though
            slot = self.write(name["words"], where)
            if any(slot == outer for outer, _ in self.loops):
                self.fail(where, f"a loop inside a loop with the same name, {name['words']!r}")
            self.loops.append((slot, _variables(items)))
            step = self.words(step, where)
            self.loops.pop()
            self.set = before
            return f"each {self.site(node['text'])} {slot} {items} {step}"
        if op == "add to":
            item, name = arguments
            item = self.words(item, where)  # before the list is made
            name = name["words"]
            if name in self.set:
                make, slot = 0, self.slots[name]
            else:  # the list is made here: always, or where no line has set it
                self.own(name, where)
                make = 2 if name in self.maybe or self.loops else 1
                slot = self.write(name, where)
            return f"append {slot} {make} {self.site(node['text'])} {item}"
        if op == "remove":
            item, name = arguments
            item, name = self.words(item, where), name["words"]
            site = self.site(node["text"])
            if name in self.set:
                items = f"var {self.slots[name]}"
            else:  # not set, it has nothing to remove: the word says so
                self.own(name, where)
                items = f"listed {self.write(name, where)} {site}"
            return self.word("remove", site, [item, items, f"text {self.program.text(name)}"])
        if op == "give":
            return self.give(arguments[0]["words"], self.site(node["text"]), where)
        values = [self.value(argument, where) for argument in arguments]
        if op == "library":
            index = self.program.library.setdefault(id(definition), (len(self.program.library), definition))[0]
            return " ".join(["library", str(index), str(self.site(node["text"])), str(len(values))] + values)
        if op == "say":
            return f"say {values[0]}"
        if op == "question":
            return f"question {values[0]}"
        if op == "is not":
            return "isnot"
        if op in NUMBERS:
            return self.word(op, self.site(node["text"]), values)
        return " ".join([op, str(self.site(node["text"]))] + values)

    def give(self, words: str, site: int, where: str) -> str:
        """`give A0`, which reads one value into the name A0, or with a number in front
        that many into a list, named by the next word and `them`."""
        several = _several(words)
        if several is None:
            return f"ask {self.write(words, where)} {site} {self.program.text(words)}"
        count, name, check = several
        if check is not None:
            self.fail(where, f"`give` with a check on each item: {check!r}")
        if not isinstance(count, int) or not _SMALLEST <= count <= _LARGEST:
            self.fail(where, f"`give` of {words.split()[0]} items")
        return f"askmany {self.write(name, where)} {self.write('them', where)} {site} {count} {self.program.text(name)}"

    @staticmethod
    def word(op: str, site: int, values: list) -> str:
        return " ".join(["word", str(NUMBERS[op]), str(site), str(len(values))] + values)

    def value(self, argument: dict, where: str) -> str:
        if "words" in argument or "kept" in argument:
            self.fail(where, "words handed over as a value")
        return self.expression(argument, where)

    def words(self, argument: dict, where: str) -> str:
        """The expression a phrase's words are, run where the phrase runs."""
        if argument.get("tree") is None:
            self.fail(where, f"words that are not an expression: {argument.get('words', argument)}")
        return self.expression(argument["tree"], where)

    def write(self, name: str, where: str) -> int:
        if not _NAME.fullmatch(name):
            self.fail(where, f"setting {name!r}, which is not a plain name")
        if name in self.shared:
            self.fail(where, f"setting the shared variable {name!r}")
        self.set.add(name)
        self.maybe.add(name)
        slot = self.slots.setdefault(name, len(self.slots))
        if slot < len(self.parameters):
            self.writes.add(slot)
        return slot

    def read(self, name: str, where: str) -> str:
        if name in self.set:
            return f"var {self.slots[name]}"
        if name in self.maybe:
            if _is_literal(name):
                self.fail(where, f"{name!r} may be read before it is set, and is a value too")
            self.own(name, where)
            return f"maybe {self.slots[name]} {self.program.text(f'unknown name {name!r}')}"
        if _is_literal(name):
            return self.literal(ast.literal_eval(name), where)
        self.own(name, where)
        return self.stops(f"unknown name {name!r}", where, written=False)
