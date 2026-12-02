"""Language-neutral operations available to non-Python definition bodies.

Adapters use this facade instead of depending on Python kernel internals. The
Python adapter keeps the historical ``self`` object for compatibility.
"""
import math
from collections.abc import Mapping
from dataclasses import dataclass
from pathlib import Path

from deflang.exception import DefException
from deflang.values import Code, Line

# The version of the host interface: BodyHost's members and the values that cross
# it. Raise it with any change an existing adapter could notice; each library
# adapter declares the one it is written for (ADAPTERS.md lists the interface).
HOST_VERSION = 1


@dataclass(frozen=True)
class HostCode:
    """A def-lang Code value, kept distinct from ordinary text across adapters."""
    text: str


@dataclass(frozen=True)
class HostLine:
    """A delayed def-lang line and its source file."""
    text: str
    file: str | None


def to_host_value(value):
    """Convert a def-lang value to the portable scalar/list/table value set."""
    if isinstance(value, Code):
        return HostCode(str(value))
    if isinstance(value, Line):
        return HostLine(str(value), str(value.file) if value.file is not None else None)
    if value is None or type(value) in (bool, int, str, bytes):
        if type(value) is int and not -(2 ** 63) <= value < 2 ** 63:
            raise DefException("integers outside the signed 64-bit range are not supported by this body adapter")
        return value
    if type(value) is float:
        if not math.isfinite(value):
            raise DefException("non-finite numbers are not supported by this body adapter")
        return value
    if isinstance(value, (list, tuple)):
        return [to_host_value(item) for item in value]
    if isinstance(value, Mapping):
        if not all(type(key) is str for key in value):
            raise DefException("body adapter tables must have text keys")
        return {key: to_host_value(item) for key, item in value.items()}
    raise DefException(f"{type(value).__name__} values cannot cross the body adapter boundary")


def from_host_value(value):
    """Convert a portable adapter value back into a def-lang value."""
    if isinstance(value, (Code, Line)):
        return value
    if isinstance(value, HostCode):
        return Code(value.text)
    if isinstance(value, HostLine):
        return Line(value.text, Path(value.file) if value.file is not None else None)
    if isinstance(value, (list, tuple)):
        return [from_host_value(item) for item in value]
    if isinstance(value, Mapping):
        if not all(type(key) is str for key in value):
            raise DefException("body adapter tables must have text keys")
        return {key: from_host_value(item) for key, item in value.items()}
    if value is None or type(value) in (bool, int, str, bytes):
        if type(value) is int and not -(2 ** 63) <= value < 2 ** 63:
            raise DefException("adapter returned an integer outside the signed 64-bit range")
        return value
    if type(value) is float and math.isfinite(value):
        return value
    raise DefException(f"{type(value).__name__} is not a valid body adapter result")


class BodyHost:
    """The stable operations a foreign-language body may request from def-lang."""

    def __init__(self, engine, definition=None, arguments=()):
        self._engine = engine
        self._definition = definition
        self._arguments = arguments

    @property
    def language(self):
        return self._definition.language if self._definition is not None else ""

    @property
    def source(self):
        return self._definition.source if self._definition is not None else ""

    @property
    def file(self):
        return str(self._engine["file"] or "")

    @property
    def program(self):
        return str(self._engine["program"])

    @property
    def answer(self):
        return to_host_value(self._engine["answer"])

    @answer.setter
    def answer(self, value):
        self._engine["answer"] = from_host_value(value)

    def argument(self, index: int):
        """Return one bound argument, converted to a portable host value."""
        if type(index) is not int or index < 0:
            raise DefException("body argument index must be a non-negative integer")
        try:
            return to_host_value(self._arguments[index])
        except IndexError:
            raise DefException(f"body has no argument A{index}") from None

    def get_variable(self, name: str):
        return to_host_value(self._engine["variables"][name])

    def set_variable(self, name: str, value):
        self._engine["variables"][name] = from_host_value(value)

    def run(self, phrase: str):
        """Run one def-lang phrase in the current scope and return its answer."""
        return to_host_value(self._engine.run(phrase))

    def run_lines(self, lines: str):
        """Run def-lang lines in the current call context."""
        return to_host_value(self._engine.run_lines(lines))

    def say(self, value):
        self._engine.say(from_host_value(value))

    @property
    def cycle(self):
        """Portable view of the active lifecycle hook, or None."""
        cycle = self._engine["cycle"]
        if cycle is None:
            return None
        definition = cycle.get("definition")
        error = cycle.get("error")
        return {
            "id": cycle["id"], "name": cycle["name"], "phase": cycle["phase"],
            "text": cycle.get("text"), "file": str(cycle["file"] or ""),
            "owner": cycle.get("owner"), "depth": cycle.get("depth", 0),
            "definition": getattr(definition, "source", None),
            "error": str(error) if error is not None else None,
            "arguments": to_host_value(cycle.get("arguments", [])),
        }

    def get_cycle_state(self, name: str):
        cycle = self._engine["cycle"]
        owner = cycle.get("owner") if cycle else None
        if cycle is None or owner is None:
            raise DefException("there is no active hook owner")
        return to_host_value(cycle["state"][owner].get(name))

    def set_cycle_state(self, name: str, value):
        cycle = self._engine["cycle"]
        owner = cycle.get("owner") if cycle else None
        if cycle is None or owner is None:
            raise DefException("there is no active hook owner")
        cycle["state"][owner][name] = from_host_value(value)
