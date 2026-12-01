"""Lower a resolved Execute state to the language-neutral build IR.

The IR contains only data. It deliberately excludes Python closures and compiled
regular-expression objects so a future kernel backend can consume it directly.
"""
from pathlib import Path
import math
import json

from deflang.exception import DefException
from deflang.values import Code, Line

IR_VERSION = 1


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


def lower_program(execute) -> dict:
    """Lower definitions, entries, aliases, file settings, and runtime lines to IR v1."""
    lower = _Lower()
    definitions = [lower.definition(definition) for definition in execute.definitions]
    entries = {kind: {} for kind in ("language", "flag", "modifier", "statement")}
    for kind, values in execute.kernel.items():
        if kind not in entries:
            continue
        for name, entry in values.items():
            entries[kind][name] = lower.entry(entry)

    # Reuse the reference kernel's conservative inverted index. Keeping candidate
    # extraction rules identical prevents an optimization from hiding a match.
    language = execute._language
    language.refresh(execute.definitions, execute.kernel["aliases"])
    phrase_patterns = [
        {
            "id": pattern_id,
            "definition": language._owner[pattern_id],
            "pattern": language._pattern[pattern_id],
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
        "phrase_index_rule": "required-words-as-case-sensitive-substrings",
        "files": files,
        "lines": lines,
        "regex_dialect": "python-re-compatible",
    }
    try:
        json.dumps(ir, allow_nan=False)
    except (TypeError, ValueError) as error:
        raise DefException(f"resolved program cannot be represented in def-lang IR: {error}") from None
    return ir
