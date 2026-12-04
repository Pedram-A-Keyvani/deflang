"""Ahead-of-time builds of a def-lang program.

`compile` reads a program the way `check` does: definitions, entries, imports and
statements marked `reading` build the language. Expressions and other statements
are recorded, not evaluated, so a build neither prints nor serves nor stops the
program. The artifact is a pickle of the same kernel state the interpreter would
have, plus the lines that still have to run and the file contexts they ran in;
`load` puts it into a fresh Execute, so compile and run share one parser and one
evaluator (see KERNEL.md).

A JSON manifest next to the artifact records the sources it came from, so
`run` can tell whether a build is still fresh. It also says how each body will
run: "compiled" (in the build), "runtime" (its adapter prepares it when it is
first called) or "language" (its language's `does` runs it).
"""
import hashlib
import json
import pickle
import platform
import shutil
import sys
from contextlib import contextmanager
from pathlib import Path
from typing import List, Optional, Tuple

from deflang import kernel as kernels
from deflang.adapters import adapter_inputs, load_body_adapter
from deflang.body_host import HOST_VERSION
from deflang.exception import DefException
from deflang.execute import Execute
from deflang.ir import lower_program
from deflang.values import Variables

FORMAT = 5
SUFFIX = ".defbuild"


def program_file(name: str) -> Path:
    """A folder is a package: its main.def. `x` is x.def."""
    path = Path(name)
    if path.is_dir():
        return path / "main.def"
    return path if path.suffix == ".def" else Path(f"{path}.def")


def artifact_for(name: str, output: Optional[str] = None) -> Path:
    """Where a build is written: build/NAME.defbuild by default."""
    file = program_file(name).resolve()
    if output:
        given = Path(output)
        return given if given.suffix else given / (file.stem + SUFFIX)
    return file.parent / "build" / (file.stem + SUFFIX)


def manifest_for(artifact: Path) -> Path:
    return artifact.with_name(artifact.name + ".json")


def ir_artifact_for(artifact: Path) -> Path:
    """The language-neutral JSON build artifact beside the Python build snapshot."""
    return artifact.with_name(artifact.name + ".ir.json")


def target_platform() -> str:
    """The platform native artifacts are built for."""
    return f"{sys.platform}-{platform.machine().lower()}"


def _all_definitions(definitions, entries: dict):
    """Every definition of a program: its own, entries' `does` and `words`, and hook bodies."""
    def walk(definition):
        if definition is None:
            return
        yield definition
        for hook in getattr(definition, "hooks", ()):
            yield from walk(hook.definition)

    for definition in definitions:
        yield from walk(definition)
    for kind in kernels.KINDS:
        for entry in entries.get(kind, {}).values():
            yield from walk(getattr(entry, "does", None))
            yield from walk(getattr(entry, "words", None))
            for hook in getattr(entry, "hooks", ()):
                yield from walk(hook.definition)


def _body_modes(execute: Execute, body_artifacts: dict) -> list:
    """How each body of the program will run in this build."""
    compiled = {id(execute.definitions[int(index)]) for index in body_artifacts}
    found, seen = [], set()
    for definition in _all_definitions(execute.definitions, execute.kernel):
        if id(definition) in seen or not definition.body:
            continue
        seen.add(id(definition))
        if id(definition) in compiled:
            mode = "compiled"
        elif definition.language in execute.body_adapters:
            mode = "runtime"
        else:
            mode = "language"
        found.append({"source": definition.source, "language": definition.language, "mode": mode,
                      "file": str(definition.file) if definition.file is not None else None})
    return found


def _environment(adapter) -> Optional[dict]:
    describe = getattr(adapter, "environment", None)
    return describe() if describe is not None else None


def mode_summary(artifact: Path) -> List[str]:
    """One line per library-adapter language: how many of its bodies run which way."""
    data = json.loads(manifest_for(artifact).read_text())
    lines = []
    for language in sorted(data.get("adapters", {})):
        modes = [body["mode"] for body in data["bodies"] if body["language"] == language]
        if modes:
            lines.append(f"{language}: {modes.count('compiled')} compiled, "
                         f"{modes.count('runtime')} prepared at run time")
    return lines


def _settings(place: dict) -> dict:
    """What a compiled build keeps of a file: how it is read, not its values."""
    return {key: place[key] for key in ("comment", "argument", "indent", "names") if key in place}


def compile_program(name: str, output: Optional[str] = None) -> Path:
    """Read `name` without evaluating its expressions and write a build artifact."""
    file = program_file(name).resolve()
    if not file.is_file():
        raise DefException(f"no program {file}")
    execute = Execute(output=lambda value: None)  # a build prints or serves nothing
    execute.program_dir = file.parent
    execute.compiling = True
    for number, line in enumerate(file.read_text().splitlines(), start=1):
        execute._line_number = number
        execute.run(line)

    target = artifact_for(name, output)
    modules_dir = target.with_name(target.name + ".modules")
    # This directory is owned by this build artifact; remove old adapter outputs
    # so an incremental compile cannot accidentally retain stale native objects.
    if modules_dir.exists():
        shutil.rmtree(modules_dir)
    body_artifacts, adapter_versions = execute.compile_body_adapters(modules_dir)
    ir = lower_program(execute)
    bodies = _body_modes(execute, body_artifacts)
    target_name = target_platform() if body_artifacts else None
    compiled_languages = {execute.definitions[int(index)].language for index in body_artifacts}
    adapters = {
        language: dict(source, environment=_environment(execute.body_adapters[language])
                       if language in compiled_languages else None)
        for language, source in execute.adapter_sources.items()
    }

    artifact = {
        "format": FORMAT,
        "host_version": HOST_VERSION,
        "target": target_name,
        "program": str(file),
        "definitions": list(execute.definitions),
        "entries": {kind: dict(execute.kernel[kind]) for kind in kernels.KINDS},
        "aliases": dict(execute.kernel["aliases"]),
        "files": {str(path): _settings(place) for path, place in execute.kernel["files"].items()},
        "lines": list(execute.compiled_lines),
        "body_artifacts": body_artifacts,
        "adapter_versions": adapter_versions,
    }
    sources = {str(file): file.stat().st_mtime_ns}
    sources.update({str(path): path.stat().st_mtime_ns for path in execute._file_times})
    sources.update({str(path): path.stat().st_mtime_ns for path in execute._adapter_file_times})

    target.parent.mkdir(parents=True, exist_ok=True)
    ir_target = ir_artifact_for(target)
    ir_text = json.dumps(ir, indent=2, sort_keys=True, allow_nan=False) + "\n"
    ir_target.write_text(ir_text)
    ir_hash = hashlib.sha256(ir_text.encode("utf-8")).hexdigest()
    with target.open("wb") as stream:
        pickle.dump(artifact, stream, protocol=pickle.HIGHEST_PROTOCOL)
    manifest_for(target).write_text(json.dumps({
        "format": FORMAT,
        "host_version": HOST_VERSION,
        "program": str(file),
        "artifact": target.name,
        "ir_artifact": ir_target.name,
        "ir_sha256": ir_hash,
        "definitions": len(execute.definitions),
        "lines": len(execute.compiled_lines),
        "adapter_versions": adapter_versions,
        "adapters": adapters,
        "bodies": bodies,
        "target": target_name,
        "sources": sources,
    }, indent=2, sort_keys=True) + "\n")
    return target


def fresh(artifact: Path) -> bool:
    """Whether the build still matches every file it read."""
    manifest = manifest_for(artifact)
    if not artifact.is_file() or not manifest.is_file():
        return False
    try:
        data = json.loads(manifest.read_text())
        ir_name = data.get("ir_artifact")
        if not ir_name or Path(ir_name).name != ir_name:
            return False
        ir_path = artifact.with_name(ir_name)
        if not ir_path.is_file():
            return False
        if data.get("format") != FORMAT or data.get("artifact") != artifact.name:
            return False
        if data.get("host_version") != HOST_VERSION:
            return False
        if data.get("target") not in (None, target_platform()):
            return False
        if not all(Path(path).is_file() and Path(path).stat().st_mtime_ns == time
                   for path, time in data.get("sources", {}).items()):
            return False
        return all(_adapter_unchanged(language, recorded)
                   for language, recorded in data.get("adapters", {}).items())
    except (DefException, KeyError, OSError, TypeError, ValueError):
        return False


def _adapter_unchanged(language: str, recorded: dict) -> bool:
    """No input file added or removed, and the same compiler environment."""
    folder = Path(recorded["folder"])
    module = (folder / recorded["declaration"].rpartition(":")[0]).resolve()
    if [str(path) for path in adapter_inputs(module, folder)] != recorded["inputs"]:
        return False
    if recorded["environment"] is None:
        return True
    adapter = load_body_adapter(language, recorded["declaration"], folder)[1]
    now = _environment(adapter)
    # without the compiler the build cannot be remade, and can still be run
    return now is None or now == recorded["environment"]


def load(artifact: Path, execute: Execute) -> List[Tuple]:
    """Put a build into `execute`; return its (kind, line, file, number) lines."""
    if not artifact.is_file():
        raise DefException(f"no compiled program {artifact}")
    with artifact.open("rb") as stream:
        data = pickle.load(stream)
    if data.get("format") != FORMAT:
        raise DefException(f"{artifact} is a build of another def-lang version")
    if data.get("host_version") != HOST_VERSION:
        raise DefException(f"{artifact} was compiled for host interface {data.get('host_version')}; "
                           f"this def-lang has {HOST_VERSION}")
    if data.get("target") not in (None, target_platform()):
        raise DefException(f"{artifact} was compiled for {data['target']}, not {target_platform()}")
    # Adapter implementations belong to the libraries that declare them. Restore
    # those registrations from the language entries before validating adapter versions.
    for language, entry in data.get("entries", {}).get("language", {}).items():
        declaration = entry.fields.get("adapter")
        if declaration is not None:
            base = Path(entry.file).parent if entry.file is not None else Path(data["program"]).parent
            execute._load_body_adapter(language, declaration, base)
    recorded_versions = data.get("adapter_versions", {})
    for language, version in recorded_versions.items():
        adapter = execute.body_adapters.get(language)
        if adapter is None:
            raise DefException(f"compiled program needs the {language!r} body adapter")
        if str(getattr(adapter, "version", "1")) != version:
            raise DefException(
                f"compiled program needs {language!r} body adapter version {version}; "
                f"found {getattr(adapter, 'version', '1')}"
            )

    execute.clear_prepared_bodies()
    execute.clean()
    execute.compiling = False
    execute.checking = False
    execute.reloading = False
    execute.program_dir = Path(data["program"]).parent
    for kind in kernels.KINDS:
        execute.kernel[kind].clear()
        execute.kernel[kind].update(data["entries"].get(kind, {}))
    execute.kernel["aliases"].clear()
    execute.kernel["aliases"].update(data.get("aliases", {}))
    execute.kernel["files"].clear()
    for name, place in data.get("files", {}).items():
        restored = kernels.new_place()
        restored.update(place)
        execute.kernel["files"][Path(name)] = restored
    execute._set_definitions(list(data.get("definitions", ())))
    execute.set_body_artifacts(
        data.get("body_artifacts", {}), artifact.with_name(artifact.name + ".modules")
    )

    # library-local hooks are modes in a build; restore them with this engine, so
    # `later`'s lines remember the file of the line that calls them. Hook bodies are
    # Definitions too, and travel inside the definition they act on.
    for definition in _all_definitions(execute.definitions, execute.kernel):
        definition.restore_hooks(execute)
    execute._language.refresh(execute.definitions, execute.kernel["aliases"])
    return [tuple(line) for line in data.get("lines", ())]


@contextmanager
def _replay_file(execute: Execute, path: Optional[Path]):
    """Read recorded lines as the file they came from, without reading it again."""
    if path is None:  # the program itself: Execute already has its place
        yield
        return
    path = Path(path)
    saved = (execute._answers, execute._variables, execute._call_indent, execute._call_comment,
             execute._entries, execute._acting, execute._scope_base, execute._scope_levels,
             execute._current_def, execute._current_entry, execute._line_number,
             execute._before, execute._answer, execute._first)
    execute._answers = []
    execute._before = execute._answer = execute._first = None
    execute._call_indent = execute._call_comment = None
    execute._entries, execute._acting = [], False
    execute._scope_base, execute._scope_levels = (), []
    execute._current_def = execute._current_entry = None
    execute._variables = Variables(path, execute._place(path), execute.kernel["shared"])
    execute._import_dirs.append(path.parent)
    execute._import_files.append(path)
    try:
        yield
    finally:
        execute._import_files.pop()
        execute._import_dirs.pop()
        (execute._answers, execute._variables, execute._call_indent, execute._call_comment,
         execute._entries, execute._acting, execute._scope_base, execute._scope_levels,
         execute._current_def, execute._current_entry, execute._line_number,
         execute._before, execute._answer, execute._first) = saved


def run_lines(execute: Execute, lines: List[Tuple], output=None):
    """Run the lines a build recorded, with the same `Execute.run` as the interpreter."""
    contexts = []
    try:
        for kind, line, file, number in lines:
            if kind == "enter":
                context = _replay_file(execute, file)
                context.__enter__()
                contexts.append(context)
            elif kind == "leave":
                if contexts:
                    contexts.pop().__exit__(None, None, None)
            elif kind == "run":
                execute._line_number = number
                result = execute.run(line)
                if result is not None and output is not None:
                    output(result)
    finally:
        for context in reversed(contexts):
            context.__exit__(None, None, None)
