"""Execution adapters for definition bodies written in other languages.

An adapter prepares a body once and invokes the prepared body with the single
def-lang engine as its host context. Adapters do not implement def-lang parsing,
phrase resolution, variables, scopes, modifiers, statements, or hooks.
"""
import hashlib
import importlib.util
import re
import sys
from pathlib import Path
from pathlib import PurePosixPath, PureWindowsPath
from typing import Any, Protocol

from deflang.body_host import HOST_VERSION
from deflang.exception import DefException


class BodyAdapter(Protocol):
    """The lifecycle a body language implements for one def-lang kernel."""

    version: str
    host_version: int  # library adapters: the BodyHost version they are written for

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
    #   environment() -> {name: text} | None
    #       what the artifacts depend on outside the adapter's files, such as the
    #       compiler version; None when it cannot be told (no compiler installed)
    #
    # A compiler must return one artifact for every definition it receives. This
    # keeps the build from silently interpreting a body that was meant to compile.


class PythonBodyAdapter:
    """Reference adapter: compile a Python definition once and call it in-process."""

    version = "1"

    def prepare(self, engine, definition):
        return definition.function()

    def call(self, engine, prepared, arguments: list):
        # Python keeps its established kernel API; foreign adapters use BodyHost.
        return prepared(engine, arguments)

    def release(self, prepared) -> None:
        pass


def adapter_inputs(module_path: Path, declared_in: Path) -> list:
    """The files a build made by this adapter depends on.

    In a library (a folder with library.toml, from the module's folder up to the
    declaring file's), every file counts: helpers may be templates or sources in
    any language. Elsewhere, as in a program's own folder, only Python files do.
    """
    top = Path(declared_in).resolve()
    folder, pattern = module_path.parent, "*.py"
    for candidate in (module_path.parent, *module_path.parent.parents):
        if not candidate.is_relative_to(top):
            break
        if (candidate / "library.toml").is_file():
            folder, pattern = candidate, "*"
            break

    def counts(path: Path) -> bool:
        parts = path.relative_to(folder).parts
        return not (path.suffix == ".pyc" or any(
            part == "__pycache__" or part.startswith(".") or ".defbuild" in part for part in parts))

    return sorted(path for path in folder.rglob(pattern) if path.is_file() and counts(path))


def load_body_adapter(language: str, declaration: str, relative_to: Path):
    """Load the adapter named by a language entry's ``adapter`` field.

    The declaration is ``relative/module.py:AdapterClass`` and is resolved from
    the file containing the language entry. The returned module stays alive with
    the adapter registration.
    """
    if not isinstance(declaration, str):
        raise DefException(f"language {language!r}: adapter must be written as relative/module.py:AdapterClass")
    module_file, separator, class_name = declaration.rpartition(":")
    if (not separator or not module_file or not re.fullmatch(r"\w+", class_name)
            or PurePosixPath(module_file).is_absolute()
            or PureWindowsPath(module_file).is_absolute() or PureWindowsPath(module_file).drive
            or ".." in PurePosixPath(module_file.replace("\\", "/")).parts):
        raise DefException(
            f"language {language!r}: adapter must be written as relative/module.py:AdapterClass"
        )
    folder = Path(relative_to).resolve()
    module_path = (folder / module_file).resolve()
    if not module_path.is_relative_to(folder) or not module_path.is_file():
        raise DefException(f"language {language!r}: adapter module is missing: {module_path}")

    name = "_deflang_library_adapter_" + hashlib.sha256(
        str(module_path).encode("utf-8")
    ).hexdigest()[:20]
    module = sys.modules.get(name)
    if module is None:
        spec = importlib.util.spec_from_file_location(
            name, module_path, submodule_search_locations=[str(folder)]
        )
        if spec is None or spec.loader is None:
            raise DefException(f"cannot load body adapter module {module_path}")
        module = importlib.util.module_from_spec(spec)
        sys.modules[name] = module
        try:
            spec.loader.exec_module(module)
        except Exception as error:
            sys.modules.pop(name, None)
            raise DefException(f"cannot load body adapter module {module_path}: {error}") from None
    try:
        adapter_type = getattr(module, class_name)
        adapter = adapter_type()
    except Exception as error:
        raise DefException(f"cannot initialize adapter for language {language!r} from {module_path}: {error}") from None
    for method in ("prepare", "call", "release"):
        if not callable(getattr(adapter, method, None)):
            raise DefException(f"body adapter {language!r} has no callable {method}()")
    if not isinstance(getattr(adapter, "version", None), (str, int)):
        raise DefException(f"body adapter {language!r} must declare a string or integer version")
    wanted = getattr(adapter, "host_version", None)
    if type(wanted) is not int:
        raise DefException(f"body adapter {language!r} must declare host_version, the version of "
                           f"the host interface it is written for (this def-lang has {HOST_VERSION})")
    if wanted != HOST_VERSION:
        raise DefException(f"body adapter {language!r} is written for host interface {wanted}; "
                           f"this def-lang has {HOST_VERSION}")
    return language, adapter, module, module_path
