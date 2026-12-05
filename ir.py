"""Lower a resolved Execute state to the language-neutral build IR.

The IR contains only data. It deliberately excludes Python closures and compiled
regular-expression objects so a future kernel backend can consume it directly.
"""
import hashlib
import ast
import json
import math
import re
from dataclasses import dataclass
from pathlib import Path

from deflang.bodies import lower_bodies
from deflang.exception import DefException
from deflang.language import _literal_words
from deflang.values import Code, Line, parse_number

IR_VERSION = 3
PHRASE_INDEX_RULE = "required-words-as-case-sensitive-substrings"
ENTRY_KINDS = ("language", "flag", "modifier", "statement")
_NO_FILE_FILTER = object()


@dataclass
class IRMatch:
    """One IR phrase match, addressed by program definition and pattern indexes."""

    definition: int
    pattern: int
    match: re.Match
    ambiguous: tuple[str | None, ...] = ()

    @property
    def keyword_spans(self) -> frozenset[tuple[int, int]]:
        named = set(self.match.re.groupindex.values())
        return frozenset(
            self.match.span(group)
            for group in range(1, self.match.re.groups + 1)
            if group not in named and self.match.start(group) != -1
        )

    @property
    def arguments(self) -> list[str]:
        names = sorted(self.match.re.groupindex, key=lambda name: int(name[1:]))
        return [self.match.group(name).strip() for name in names]


@dataclass
class IRLiteral:
    value: object


@dataclass
class IRName:
    name: str


@dataclass
class IRCall:
    definition: int
    pattern: int
    arguments: list
    text: str
    lost: bool = False


def evaluate_expression(expression, *, lookup, call):
    """Evaluate IR nodes through kernel-supplied name and phrase operations.

    This keeps the tree and its recursive evaluation independent of Python
    kernel internals. `lookup(name)` resolves variables; `call(index, args, text)`
    dispatches a phrase through the active kernel and body-language adapter.
    """
    if isinstance(expression, IRLiteral):
        return expression.value
    if isinstance(expression, IRName):
        return lookup(expression.name) if callable(lookup) else lookup[expression.name]
    if isinstance(expression, IRCall):
        arguments = [argument if isinstance(argument, str) else evaluate_expression(
            argument, lookup=lookup, call=call
        ) for argument in expression.arguments]
        return call(expression.definition, arguments, expression.text)
    raise DefException(f"cannot evaluate IR expression {type(expression).__name__}")


def _path(value):
    return str(value) if value is not None else None


def _value(value):
    """Return a JSON-compatible value while preserving def-lang tagged strings."""
    if isinstance(value, Code):
        return {"$type": "code", "text": str(value)}
    if isinstance(value, Line):
        return {"$type": "line", "text": str(value), "file": _path(value.file)}
    if value is None or type(value) in (bool, int, float, str):
        if type(value) is float and not math.isfinite(value):
            raise DefException("cannot lower a non-finite number to def-lang IR")
        return value
    if isinstance(value, Path):
        return str(value)
    if isinstance(value, (list, tuple)):
        return [_value(item) for item in value]
    if isinstance(value, dict):
        if not all(type(key) is str for key in value):
            raise DefException("cannot lower a def-lang table with non-text keys to IR")
        return {key: _value(item) for key, item in value.items()}
    raise DefException(f"cannot lower {type(value).__name__} to def-lang IR")


class _Lower:
    def __init__(self):
        self.definitions = []
        self.definition_ids = {}
        self.lowered = {}  # id -> the Definition lowered there
        self.entries = []
        self.entry_ids = {}

    def definition(self, definition):
        if definition is None:
            return None
        key = id(definition)
        if key in self.definition_ids:
            return self.definition_ids[key]
        index = len(self.definitions)
        self.definition_ids[key] = index
        self.lowered[index] = definition
        self.definitions.append(None)  # reserve before lowering recursive hook bodies
        hooks = []
        for hook in getattr(definition, "hooks", ()) or ():
            hooks.append({
                "cycle": hook.cycle,
                "phase": hook.phase,
                "definition": self.definition(hook.definition),
                "owner": hook.owner,
            })
        self.definitions[index] = {
            "source": definition.source,
            "language": definition.language,
            "file": _path(definition.file),
            "flags": _value(definition.flags),
            "indent": definition.indent,
            "comment": definition.comment,
            "in_place": definition.in_place,
            "pattern_mode": definition.pattern_mode,
            "argument_mode": definition.argument_mode,
            "visibility": definition.visibility,
            "patterns": [pattern.pattern for pattern in definition.patterns],
            "body": list(definition.body),
            "hooks": hooks,
        }
        return index

    def entry(self, entry):
        if entry is None:
            return None
        key = id(entry)
        if key in self.entry_ids:
            return self.entry_ids[key]
        index = len(self.entries)
        self.entry_ids[key] = index
        self.entries.append(None)  # reserve before lowering a replaced entry chain
        self.entries[index] = {
            "kind": entry.kind,
            "name": entry.name,
            "fields": _value(entry.fields),
            "does": self.definition(entry.does),
            "words": self.definition(entry.words),
            "file": _path(entry.file),
            "built_in": entry.built_in,
            "reading": entry.reading,
            "line": entry.line,
            "hooks": [
                {"cycle": hook.cycle, "phase": hook.phase,
                 "definition": self.definition(hook.definition), "owner": hook.owner}
                for hook in entry.hooks
            ],
            "replaced": self.entry(entry.replaced),
        }
        return index


def lower_program(execute, names_set=None, partial=False) -> dict:
    """Lower definitions, entries, aliases, file settings, and runtime lines to IR v1."""
    lower = _Lower()
    definitions = [lower.definition(definition) for definition in execute.definitions]
    entries = {kind: {} for kind in ENTRY_KINDS}
    for kind, values in execute.kernel.items():
        if kind not in entries:
            continue
        for name, entry in values.items():
            entries[kind][name] = lower.entry(entry)

    # the bodies a compiler can read as trees; the others say why not
    for index, body in lower_bodies(execute, dict(lower.lowered), lower.definition_ids, _value, names_set,
                                    partial).items():
        lower.definitions[index]["tree"] = body

    # Reuse the reference kernel's conservative inverted index. Keeping candidate
    # extraction rules identical prevents an optimization from hiding a match.
    language = execute._language
    language.refresh(execute.definitions, execute.kernel["aliases"])
    phrase_patterns = [
        {
            "id": pattern_id,
            "definition": language._owner[pattern_id],
            "pattern": language._pattern[pattern_id],
            "regex": language._definitions[language._owner[pattern_id]].patterns[
                language._pattern[pattern_id]
            ].pattern,
            "required_words": sorted(language._required[pattern_id]),
        }
        for pattern_id in range(len(language._required))
    ]
    phrase_word_index = {
        word: list(pattern_ids)
        for word, pattern_ids in sorted(language._word_index.items())
    }
    alias_rules = []
    for length, pattern, expansion in language._aliases:
        alias_rules.append({
            "length": length,
            "pattern": pattern.pattern,
            "expansion": expansion,
        })

    files = []
    for file, place in execute.kernel["files"].items():
        files.append({
            "file": _path(file),
            "settings": {
                key: _value(place[key])
                for key in ("comment", "argument", "indent", "names")
                if key in place
            },
        })

    lines = []
    for kind, line, file, number in execute.compiled_lines:
        lines.append({"kind": kind, "text": line, "file": _path(file), "line": number})

    ir = {
        "ir_version": IR_VERSION,
        "program": _path(execute.program_dir),
        "program_definitions": definitions,
        "definition_records": lower.definitions,
        "entries": entries,
        "entry_records": lower.entries,
        "aliases": _value(dict(execute.kernel["aliases"])),
        "alias_rules": alias_rules,
        "phrase_patterns": phrase_patterns,
        "phrase_word_index": phrase_word_index,
        "phrase_unindexed_patterns": list(language._unindexed),
        "phrase_index_rule": PHRASE_INDEX_RULE,
        "files": files,
        "lines": lines,
        "regex_dialect": "python-re-compatible",
    }
    validate_ir(ir)
    try:
        json.dumps(ir, allow_nan=False)
    except (TypeError, ValueError) as error:
        raise DefException(f"resolved program cannot be represented in def-lang IR: {error}") from None
    return ir


def validate_phrase_index(ir: dict) -> None:
    """Reject a missing, stale, or unsafe phrase index in an IR snapshot.

    Rebuilding the expected postings from each pattern's required words proves
    the index cannot omit a pattern that the reference kernel would consider.
    """
    if not isinstance(ir, dict) or ir.get("ir_version") != IR_VERSION:
        raise DefException("unsupported def-lang IR version")
    if ir.get("phrase_index_rule") != PHRASE_INDEX_RULE:
        raise DefException("unsupported def-lang phrase index rule")
    definitions = ir.get("definition_records")
    roots = ir.get("program_definitions")
    patterns = ir.get("phrase_patterns")
    if not isinstance(definitions, list) or not isinstance(roots, list) or not isinstance(patterns, list):
        raise DefException("def-lang IR is missing its definition or phrase records")

    expected_patterns = []
    for definition_index in roots:
        if type(definition_index) is not int or not 0 <= definition_index < len(definitions):
            raise DefException("def-lang IR refers to an unknown program definition")
        definition = definitions[definition_index]
        if not isinstance(definition, dict) or not isinstance(definition.get("patterns"), list):
            raise DefException("def-lang IR has an invalid definition record")
        for pattern_index, _ in enumerate(definition["patterns"]):
            expected_patterns.append((definition_index, pattern_index))

    if len(patterns) != len(expected_patterns):
        raise DefException("def-lang IR phrase index does not cover every definition pattern")
    expected_postings = {}
    expected_unindexed = []
    for pattern_id, (record, expected) in enumerate(zip(patterns, expected_patterns)):
        if (not isinstance(record, dict) or type(record.get("id")) is not int
                or record["id"] != pattern_id):
            raise DefException("def-lang IR phrase pattern ids are invalid")
        if (type(record.get("definition")) is not int or type(record.get("pattern")) is not int
                or (record["definition"], record["pattern"]) != expected):
            raise DefException("def-lang IR phrase pattern points to the wrong definition")
        required = record.get("required_words")
        if (not isinstance(required, list) or any(type(word) is not str for word in required)
                or required != sorted(set(required))):
            raise DefException("def-lang IR phrase pattern has invalid required words")
        definition_index, pattern_index = expected
        definition = definitions[definition_index]
        pattern_text = definition["patterns"][pattern_index]
        flags = definition.get("flags", {})
        if type(pattern_text) is not str or not isinstance(flags, dict):
            raise DefException("def-lang IR has invalid pattern or flag data")
        if record.get("regex") != pattern_text:
            raise DefException("def-lang IR phrase regex does not match its definition")
        try:
            expected_required = (set() if "regex" in flags
                                 else _literal_words(re.compile(pattern_text)))
        except re.error:
            raise DefException("def-lang IR contains an invalid phrase pattern") from None
        if required != sorted(expected_required):
            raise DefException("def-lang IR phrase index does not match its pattern")
        if not required:
            expected_unindexed.append(pattern_id)
        for word in required:
            expected_postings.setdefault(word, []).append(pattern_id)

    postings = ir.get("phrase_word_index")
    if not isinstance(postings, dict) or postings != expected_postings:
        raise DefException("def-lang IR phrase word index is incomplete or inconsistent")
    if ir.get("phrase_unindexed_patterns") != expected_unindexed:
        raise DefException("def-lang IR unindexed phrase patterns are inconsistent")


def validate_ir(ir: dict) -> None:
    """Validate references and derived data before a backend consumes the IR."""
    validate_phrase_index(ir)
    if ir.get("regex_dialect") != "python-re-compatible":
        raise DefException("unsupported def-lang IR regex dialect")
    definitions = ir["definition_records"]
    for definition in definitions:
        if not isinstance(definition, dict):
            raise DefException("def-lang IR has an invalid definition record")
        for key in ("source", "language"):
            if definition.get(key) is not None and type(definition[key]) is not str:
                raise DefException(f"def-lang IR definition has invalid {key}")
        if definition.get("visibility") not in ("everywhere", "file"):
            raise DefException("def-lang IR definition has unsupported visibility")
        if definition.get("argument_mode") not in ("values", "written", "kept"):
            raise DefException("def-lang IR definition has unsupported argument mode")
        if definition.get("pattern_mode") not in ("readable", "regex"):
            raise DefException("def-lang IR definition has unsupported pattern mode")
        if "tree" in definition:
            _validate_body(definition["tree"], len(definitions))
        if definition.get("file") is not None and type(definition["file"]) is not str:
            raise DefException("def-lang IR definition has invalid source file")
        if not isinstance(definition.get("body"), list) or not all(
                type(line) is str for line in definition["body"]):
            raise DefException("def-lang IR definition has invalid body lines")
        for hook in definition.get("hooks", ()):
            _validate_hook(hook, len(definitions))

    entry_records = ir.get("entry_records")
    entries = ir.get("entries")
    if not isinstance(entry_records, list) or not isinstance(entries, dict):
        raise DefException("def-lang IR is missing its entry records")
    if set(entries) != set(ENTRY_KINDS):
        raise DefException("def-lang IR has unknown or missing entry kinds")
    for kind, named_entries in entries.items():
        if not isinstance(named_entries, dict):
            raise DefException("def-lang IR has an invalid entry map")
        for name, entry_index in named_entries.items():
            if type(entry_index) is not int or not 0 <= entry_index < len(entry_records):
                raise DefException("def-lang IR entry map refers to an unknown entry")
            record = entry_records[entry_index]
            if not isinstance(record, dict) or (record.get("kind"), record.get("name")) != (kind, name):
                raise DefException("def-lang IR entry map points to the wrong entry")

    for entry in entry_records:
        if not isinstance(entry, dict):
            raise DefException("def-lang IR has an invalid entry record")
        if type(entry.get("kind")) is not str or type(entry.get("name")) is not str:
            raise DefException("def-lang IR entry has an invalid kind or name")
        for key in ("does", "words"):
            index = entry.get(key)
            if index is not None and (type(index) is not int or not 0 <= index < len(definitions)):
                raise DefException("def-lang IR entry refers to an unknown definition")
        replaced = entry.get("replaced")
        if replaced is not None and (type(replaced) is not int or not 0 <= replaced < len(entry_records)):
            raise DefException("def-lang IR entry refers to an unknown replacement")
        for hook in entry.get("hooks", ()):
            _validate_hook(hook, len(definitions))

    aliases = ir.get("aliases")
    rules = ir.get("alias_rules")
    if not isinstance(aliases, dict) or not isinstance(rules, list):
        raise DefException("def-lang IR has invalid alias data")
    expected_rules = []
    for phrase, words in aliases.items():
        normalized = " ".join(str(phrase).split())
        pattern = r"(?<!\S)" + r"\s+".join(map(re.escape, normalized.split())) + r"(?!\S)"
        expected_rules.append({
            "length": len(normalized), "pattern": pattern,
            "expansion": str(words).strip(),
        })
    expected_rules.sort(key=lambda rule: -rule["length"])
    if rules != expected_rules:
        raise DefException("def-lang IR alias rules are missing or out of order")

    lines = ir.get("lines")
    if not isinstance(lines, list) or any(
            not isinstance(line, dict) or type(line.get("kind")) is not str
            or type(line.get("text")) is not str or type(line.get("line")) is not int
            or (line.get("file") is not None and type(line["file"]) is not str)
            for line in lines):
        raise DefException("def-lang IR has invalid runtime lines")


def _validate_body(body, definition_count: int) -> None:
    """A lowered body is lines of trees, or the reason there are none (bodies.py)."""
    invalid = DefException("def-lang IR has an invalid body tree")
    if not isinstance(body, dict) or type(body.get("language")) is not str:
        raise invalid
    if type(body.get("unsupported")) is str:
        return
    lines = body.get("lines")
    if not isinstance(lines, list) or not lines:
        raise invalid
    waiting, below = [], list(lines)
    while below:
        line = below.pop()
        if not isinstance(line, dict) or type(line.get("text")) is not str:
            raise invalid
        waiting.append(line.get("tree"))
        if "lines" in line:
            if not isinstance(line["lines"], list) or not line["lines"]:
                raise invalid
            below += line["lines"]
    while waiting:
        node = waiting.pop()
        if not isinstance(node, dict):
            raise invalid
        if "literal" in node or type(node.get("name")) is str or type(node.get("error")) is str:
            continue
        target, arguments = node.get("call"), node.get("arguments")
        if (type(target) is not int or not 0 <= target < definition_count
                or type(node.get("text")) is not str or not isinstance(arguments, list)):
            raise invalid
        for argument in arguments:
            if isinstance(argument, dict) and type(argument.get("words")) is str:
                if argument.get("tree") is not None:
                    waiting.append(argument["tree"])
            elif not (isinstance(argument, dict) and type(argument.get("kept")) is str):
                waiting.append(argument)


def _validate_hook(hook, definition_count: int) -> None:
    if not isinstance(hook, dict) or type(hook.get("definition")) is not int:
        raise DefException("def-lang IR has an invalid hook")
    if not 0 <= hook["definition"] < definition_count:
        raise DefException("def-lang IR hook refers to an unknown definition")
    if type(hook.get("cycle")) is not str or type(hook.get("phase")) is not str:
        raise DefException("def-lang IR hook has an invalid cycle or phase")


def load_ir(path: Path, *, expected_sha256: str | None = None) -> dict:
    """Load and validate an IR JSON file independently of Python build objects."""
    try:
        raw = Path(path).read_bytes()
    except (OSError, TypeError, ValueError) as error:
        raise DefException(f"cannot read def-lang IR {path}: {error}") from None
    if expected_sha256 is not None and hashlib.sha256(raw).hexdigest() != expected_sha256:
        raise DefException(f"def-lang IR digest does not match the build manifest: {path}")
    try:
        ir = json.loads(raw)
    except (UnicodeDecodeError, ValueError) as error:
        raise DefException(f"cannot parse def-lang IR {path}: {error}") from None
    try:
        validate_ir(ir)
    except DefException:
        raise
    except (IndexError, KeyError, TypeError) as error:
        raise DefException(f"invalid def-lang IR {path}: {error}") from None
    return ir


class IRPhraseIndex:
    """Query the serialized phrase postings without Python Definition objects.

    Returned definition indexes address ``program_definitions``; returned
    pattern indexes address that definition record's ``patterns`` list.
    """

    def __init__(self, ir: dict):
        validate_ir(ir)
        self._patterns = ir["phrase_patterns"]
        self._word_index = ir["phrase_word_index"]
        self._unindexed = ir["phrase_unindexed_patterns"]
        self._definition_records = ir["definition_records"]
        self._root_definitions = ir["program_definitions"]
        self._definition_slots = {
            record_index: slot for slot, record_index in enumerate(self._root_definitions)
        }
        self._compiled_patterns = {
            slot: [re.compile(pattern) for pattern in
                   self._definition_records[record_index]["patterns"]]
            for slot, record_index in enumerate(self._root_definitions)
        }
        self._aliases = tuple(
            (re.compile(rule["pattern"]), rule["expansion"])
            for rule in ir["alias_rules"]
        )

    def apply_aliases(self, text: str, *, acting: bool = False) -> str:
        """Apply normalized alias rules in their stored priority order."""
        if type(text) is not str:
            raise DefException("IR alias expansion expects text")
        if acting:
            return text
        for pattern, expansion in self._aliases:
            text = pattern.sub(lambda _: expansion, text)
        return text

    def candidate_patterns(self, text: str) -> dict[int, list[int]]:
        """Return only patterns that could match, grouped in source order.

        Fixed words use case-sensitive substring checks, matching the Python
        kernel's conservative index. The regex still decides whether a match
        exists; this method only filters possible candidates.
        """
        if type(text) is not str:
            raise DefException("IR phrase lookup expects text")
        ids = set(self._unindexed)
        for word, pattern_ids in self._word_index.items():
            if word in text:
                ids.update(pattern_ids)
        found = {}
        for pattern_id in sorted(ids):
            pattern = self._patterns[pattern_id]
            if all(word in text for word in pattern["required_words"]):
                slot = self._definition_slots[pattern["definition"]]
                found.setdefault(slot, []).append(pattern["pattern"])
        return found

    def matching_patterns(self, text: str, *, file=_NO_FILE_FILTER) -> list[IRMatch]:
        """Run candidate regexes and apply file-only visibility."""
        matches = []
        for definition_slot, pattern_indexes in self.candidate_patterns(text).items():
            definition = self._definition_records[self._root_definitions[definition_slot]]
            if (file is not _NO_FILE_FILTER and definition["visibility"] == "file"
                    and definition["file"] != _path(file)):
                continue
            for pattern_index in pattern_indexes:
                match = self._compiled_patterns[definition_slot][pattern_index].fullmatch(text)
                if match is not None:
                    matches.append(IRMatch(definition_slot, pattern_index, match))

        return matches

    def ranked_matches(self, text: str, *, file=_NO_FILE_FILTER, scopes=()) -> list[IRMatch]:
        """Order visible matches using the kernel's phrase precedence rules."""
        candidates = self.matching_patterns(text, file=file)
        if not candidates:
            return []
        spans = [match.keyword_spans for match in candidates]
        kept = [match for match, fixed in zip(candidates, spans)
                if not (fixed and any(fixed < other for other in spans))]
        kept = [match for match in kept if not any(
            _wraps(outer, match, text, self._definition_records, self._root_definitions)
            for outer in kept if outer is not match
        )]
        kept = self._scope_matches(kept, scopes)
        words = [match for match in kept if not match.keyword_spans]
        rank = lambda match: (match.definition, match.pattern)
        return sorted(words, key=rank) + sorted(
            (match for match in kept if match.keyword_spans), key=rank
        )

    def _scope_matches(self, matches: list[IRMatch], scopes) -> list[IRMatch]:
        groups = {}
        for match in matches:
            if match.keyword_spans:
                argument_spans = tuple(
                    match.match.span(name) for name in sorted(match.match.re.groupindex)
                )
                groups.setdefault((match.keyword_spans, argument_spans), []).append(match)

        dropped, ambiguous = set(), {}
        for group in groups.values():
            files = {self._definition_file(match.definition) for match in group}
            if len(files) < 2:
                continue
            scoped = [match for match in group
                      if self._in_scope(self._definition_file(match.definition), scopes)] or group
            dropped.update(id(match) for match in group if match is not scoped[0])
            scoped_files = {self._definition_file(match.definition) for match in scoped}
            if len(scoped_files) > 1:
                ambiguous[id(scoped[0])] = tuple(sorted(scoped_files, key=lambda path: path or ""))
        return [IRMatch(match.definition, match.pattern, match.match, ambiguous.get(id(match), ()))
                for match in matches if id(match) not in dropped]

    def _definition_file(self, definition_slot: int):
        record = self._definition_records[self._root_definitions[definition_slot]]
        return record["file"]

    @staticmethod
    def _in_scope(file, scopes) -> bool:
        file_path = Path(file) if file is not None else None
        for level in scopes:
            for place in level:
                place_path = Path(place)
                if file_path == place_path or (
                        file_path is not None and place_path.is_dir()
                        and file_path.is_relative_to(place_path)):
                    return True
        return False


_STRING_SLOT = re.compile("(\\d+)")


class IRExpressionParser:
    """Parse expressions into IR nodes using the serialized phrase definitions.

    This mirrors the Python parser's phrase and argument selection. It does not
    evaluate calls or own variables; a kernel backend supplies those operations.
    """

    def __init__(self, ir: dict, *, variables=(), file=_NO_FILE_FILTER,
                 scopes=(), acting: bool = False):
        validate_ir(ir)
        self.index = IRPhraseIndex(ir)
        self._definitions = ir["definition_records"]
        self._roots = ir["program_definitions"]
        self.variables = variables
        self.file = file
        self.scopes = scopes
        self.acting = acting

    def parse(self, text: str):
        if type(text) is not str:
            raise DefException("IR expression parser expects text")
        masked, strings = self._mask_strings(text)
        masked = self.index.apply_aliases(masked, acting=self.acting)
        return self._parse(masked, strings)

    @staticmethod
    def _mask_strings(text: str):
        strings = []

        def replace(match):
            strings.append(match.group(1))
            return f"{len(strings) - 1}"

        masked = re.sub(r'"([^"]*)"', replace, text)
        if '"' in masked:
            raise DefException(f"missing closing quote in: {text.strip()}")
        return masked, strings

    @staticmethod
    def _unmask(text: str, strings: list[str]) -> str:
        return _STRING_SLOT.sub(lambda match: f'"{strings[int(match.group(1))]}"', text)

    def _parse(self, text: str, strings: list[str]):
        text = text.strip()
        if not text:
            return IRLiteral(None)
        value = parse_number(text)
        if value is not None:
            return IRLiteral(value)
        if text.startswith("[") and text.endswith("]"):
            try:
                return IRLiteral(ast.literal_eval(self._unmask(text, strings)))
            except (ValueError, SyntaxError):
                pass
        if (match := _STRING_SLOT.fullmatch(text)) is not None:
            return IRLiteral(strings[int(match.group(1))])

        chosen = None
        matches = self.index.ranked_matches(
            text,
            **({"file": self.file} if self.file is not _NO_FILE_FILTER else {}),
            scopes=self.scopes,
        )
        for match in matches:
            if match.ambiguous:
                paths = ", ".join(path or "the program" for path in match.ambiguous)
                raise DefException(
                    f"'{self._unmask(text, strings)}' is ambiguous between {paths}; "
                    f"use a scope to choose one"
                )
            node = self._call(match, text, strings)
            if not self._lost(node):
                return node
            if chosen is None:
                chosen = node
        if chosen is not None:
            chosen.lost = True
            return chosen
        return IRName(self._unmask(text, strings))

    def _call(self, match: IRMatch, text: str, strings: list[str]) -> IRCall:
        definition = self._definitions[self._roots[match.definition]]
        arguments = [match.match.group(name).strip()
                     for name in sorted(match.match.re.groupindex, key=lambda name: int(name[1:]))]
        mode = definition["argument_mode"]
        if mode == "values":
            values = [self._parse(argument, strings) for argument in arguments]
        else:
            values = [self._unmask(argument, strings) for argument in arguments]
            if mode == "kept":
                values = [Line(argument, None if self.file is _NO_FILE_FILTER else self.file)
                          for argument in values]
        return IRCall(match.definition, match.pattern, values, self._unmask(text, strings))

    def _lost(self, node: IRCall) -> bool:
        definition = self._definitions[self._roots[node.definition]]
        values = node.arguments
        if definition["argument_mode"] != "values":
            if definition["language"] != "def" or any(isinstance(value, Line) for value in values):
                return False
            parsed_values = []
            for value in values:
                masked, nested_strings = self._mask_strings(value)
                masked = self.index.apply_aliases(masked, acting=self.acting)
                parsed_values.append(self._parse(masked, nested_strings))
            values = parsed_values
        for value in values:
            if isinstance(value, IRCall) and value.lost:
                return True
            if isinstance(value, IRName) and value.name not in self.variables:
                try:
                    ast.literal_eval(value.name)
                except (ValueError, SyntaxError):
                    return True
        return False


def _edges(match: IRMatch) -> tuple[int, int]:
    spans = match.keyword_spans
    return min(start for start, _ in spans), max(end for _, end in spans)


def _is_sentence(match: IRMatch, text: str, definitions: list, roots: list) -> bool:
    definition = definitions[roots[match.definition]]
    return (definition["argument_mode"] != "values" and len(match.keyword_spans) >= 2
            and _edges(match)[0] == len(text) - len(text.lstrip()))


def _wraps(a: IRMatch, b: IRMatch, text: str, definitions: list, roots: list) -> bool:
    """Mirror tree.wraps(): brackets and leading sentence phrases wrap matches."""
    a_spans, b_spans = a.keyword_spans, b.keyword_spans
    if len(a_spans) < 2 or not b_spans or a_spans <= b_spans:
        return False
    first, last = _edges(a)
    inside_first, inside_last = _edges(b)
    if first <= inside_first and inside_last <= last:
        return True
    closing = inside_last >= len(text.rstrip()) and any(
        start < end for start, end in b_spans
    )
    return (_is_sentence(a, text, definitions, roots)
            and inside_first >= last and not closing)
