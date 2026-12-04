"""Helpers for def-lang values. They are also available inside def bodies."""
import copy
import re
from collections.abc import MutableMapping
from typing import Optional

from deflang.exception import DefException

_NUMBER = re.compile(r"[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?")


class Code(str):
    """Text a language made (HTML, JavaScript): your own code, so a language puts it
    into another def as it is, never escaped."""


class Line(str):
    """A line kept to run later, where it was written (a definition whose arguments are
    kept, like the flag `later`'s): its text, and `line.file`, the file it is in."""

    def __new__(cls, text: str, file=None):
        line = super().__new__(cls, text)
        line.file = file
        return line


def kept(value):
    """What a word that keeps a value (`is`, `add ... to`) keeps: a list or table of
    its own, copied now. A word that only names a value keeps nothing and passes it on."""
    return copy.deepcopy(value) if isinstance(value, (list, dict)) else value


def parse_number(text: str):
    """Return the number written in `text`, or None if it isn't a number literal."""
    text = text.strip()
    if not _NUMBER.fullmatch(text):
        return None
    try:
        return int(text)
    except ValueError:
        return tidy(float(text))


def tidy(value: float):
    """5.0 -> 5, 2.5 -> 2.5"""
    if isinstance(value, float) and value.is_integer():
        return int(value)
    return value


def number(value):
    """Convert a value to a number, or raise a DefException explaining why not."""
    if isinstance(value, bool):
        return int(value)
    if isinstance(value, (int, float)):
        return tidy(value)
    if isinstance(value, str):
        parsed = parse_number(value)
        if parsed is not None:
            return parsed
    raise DefException(f"expected a number, got {describe(value)}")


def describe(value) -> str:
    return "nothing" if value is None else repr(value)


def as_text(value) -> str:
    """How a value looks when printed or joined into text."""
    if value is None:
        return ""
    if isinstance(value, float):
        return str(tidy(value))
    return str(value)


def as_code(value) -> str:
    """Turn a value back into def-lang source code that evaluates to it."""
    if isinstance(value, str):
        return f'"{value}"' if '"' not in value else repr(value)
    if isinstance(value, float):
        return str(tidy(value))
    return repr(value)


class _Item:
    """The item of a list a loop's name is, as a place a name can be linked to. Once
    the item is no longer where it was, setting the name leaves the list alone."""

    def __init__(self, items: list, index: int):
        self.items, self.index, self.value = items, index, items[index]

    def __contains__(self, name):
        return True

    def __getitem__(self, name):
        return self.value

    def __setitem__(self, name, value):
        if self.index < len(self.items) and self.items[self.index] is self.value:
            self.items[self.index] = value
        self.value = value


class Variables(MutableMapping):
    """The variables some lines see: a def call's own (if they run in one), then their
    file's, with the shared names the file uses. Setting a shared name the file uses
    changes the shared one; any other name is the def call's own, or else the file's.

    `place` is the file's place in the kernel (kernel["files"][FILE]): its "variables",
    and its "names", the shared variables it uses: {NAME: (FILE, NAME)}. `shared` is
    kernel["shared"], their values: {(FILE, NAME): value}."""

    def __init__(self, file, place: dict, shared: dict, own: Optional[dict] = None):
        self.file = file
        self.mine = place["variables"]
        self.names = place["names"]
        self.shared = shared
        self.own = own
        self.links = {}  # names that are a variable elsewhere: {name: (Variables, name)}

    def link(self, name, place: tuple):
        """From here on, `name` is the variable at `place`, a (Variables, name):
        reading it and setting it read and set that one."""
        other, there = place
        # straight to the variable itself: a def that hands its argument on, level after
        # level, would else look for it through them all
        while isinstance(other, Variables) and there in other.links:
            other, there = other.links[there]
        self.links[name] = (other, there)

    def for_each(self, name, items: list, run):
        """Call `run` once for each item of `items`, with `name` naming that item:
        setting the name replaces the item in the list. Afterwards the name has the
        last item, and is again what it was before."""
        before = self.links.pop(name, None)
        item = None
        try:
            index = 0
            while index < len(items):  # items added during the loop are reached
                item = _Item(items, index)
                self.links[name] = (item, name)
                run()
                index += 1
        finally:
            self.links.pop(name, None)
            if before is not None:
                self.links[name] = before
            if item is not None:
                self[name] = item.value

    def _key(self, name):
        """The shared variable `name` means in this file, or None."""
        if self.own and name in self.own:
            return None
        return self.names.get(name)

    def __getitem__(self, name):
        if name in self.links:
            other, there = self.links[name]
            return other[there]
        if self.own is not None and name in self.own:
            return self.own[name]
        if (key := self._key(name)) is not None:
            return self.shared[key]
        return self.mine[name]

    def __setitem__(self, name, value):
        if name in self.links:
            other, there = self.links[name]
            other[there] = value
        elif (key := self._key(name)) is not None:
            self.shared[key] = value
        elif self.own is not None:
            self.own[name] = value
        else:
            self.mine[name] = value

    def __delitem__(self, name):
        if self.links.pop(name, None) is not None:
            if self.own is not None:
                self.own.pop(name, None)  # only the name goes, not the variable it was
            return
        if self.own is not None and name in self.own:
            del self.own[name]
        elif (key := self._key(name)) is not None:
            del self.shared[key]
        else:
            del self.mine[name]

    def _all(self) -> dict:
        used = {n: self.shared[k] for n, k in self.names.items() if k in self.shared}
        linked = {n: other[there] for n, (other, there) in self.links.items() if there in other}
        return {**self.mine, **used, **(self.own or {}), **linked}

    def __iter__(self):
        return iter(self._all())

    def __len__(self):
        return len(self._all())


class _NotUTF8(UnicodeDecodeError):
    """Input that is not UTF-8, said as a native executable says it."""

    def __str__(self):
        return "the input is not UTF-8"


_NotUTF8.__name__ = "UnicodeDecodeError"


def read_input(prompt=""):
    """`input` for Python bodies."""
    try:
        line = input(prompt)
        line.encode("utf-8")  # bytes that were no UTF-8, kept by surrogateescape
    except UnicodeError as error:
        found = error.object if isinstance(error.object, bytes) else b""
        raise _NotUTF8("utf-8", found, 0, 0, "") from None
    return line
