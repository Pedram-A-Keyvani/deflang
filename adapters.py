"""Execution adapters for definition bodies written in other languages.

An adapter prepares a body once and invokes the prepared body with the single
def-lang engine as its host context. Adapters do not implement def-lang parsing,
phrase resolution, variables, scopes, modifiers, statements, or hooks.
"""
from typing import Any, Protocol


class BodyAdapter(Protocol):
    """The lifecycle a body language implements for one def-lang kernel."""

    version: str

    def prepare(self, engine, definition) -> Any:
        """Compile or otherwise prepare a definition's body."""
        ...

    def call(self, host, prepared: Any, arguments: list):
        """Run a prepared body through the language-neutral host contract."""
        ...

    def release(self, prepared: Any) -> None:
        """Release resources held by a prepared body, if needed."""
        ...

    # Ahead-of-time adapters may additionally implement:
    #
    #   compile(engine, definitions, output_dir) -> {index: serializable artifact}
    #   load(engine, definition, artifact, module_dir) -> prepared body
    #
    # A compiler must return one artifact for every definition it receives. This
    # keeps the build from silently interpreting a body that was meant to compile.


class PythonBodyAdapter:
    """Reference adapter: compile a Python definition once and call it in-process."""

    version = "1"

    def prepare(self, engine, definition):
        return definition.function()

    def call(self, host, prepared, arguments: list):
        # Python keeps its established kernel API; foreign adapters use BodyHost.
        return prepared(host._engine, arguments)

    def release(self, prepared) -> None:
        pass
