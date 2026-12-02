import copy
import hashlib
import io
import json
import os
import shutil
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest.mock import patch

from deflang.__main__ import run_command
from deflang.adapters import load_body_adapter
from deflang.body_host import HOST_VERSION, BodyHost, HostCode, HostLine
from deflang.build import compile_program, fresh, ir_artifact_for, load, manifest_for, mode_summary, run_lines
from deflang.definition import Definition, Hook
from deflang.exception import DefException
from deflang.execute import Execute
from deflang.kernel import Entry
from deflang.ir import (
    IRCall, IRExpressionParser, IRLiteral, IRName, IRPhraseIndex,
    evaluate_expression, load_ir, lower_program, validate_phrase_index,
)
from deflang.tree import Call as PythonCall, Literal as PythonLiteral
from deflang.values import Code, Line

RUST_LIBRARY = Path(__file__).resolve().parents[2] / "deflang-lib" / "language" / "rust"


def install_rust_library(folder):
    target = Path(folder) / "libraries" / "rust"
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copytree(RUST_LIBRARY, target)
    return target


class IRPhraseIndexTests(unittest.TestCase):
    def make_ir(self):
        engine = Execute(output=lambda value: None)
        definition = Definition(
            source="python A0 sum A1",
            language="python",
            file=Path("/tmp/visible.def"),
        )
        definition.add_patterns("A0 sum A1", "A")
        definition.visibility = "file"
        definition.seen_by = lambda file: file == definition.file
        engine.definitions.append(definition)
        engine.kernel["aliases"]["plus"] = "sum"
        return lower_program(engine)

    def test_alias_index_regex_and_visibility(self):
        ir = self.make_ir()
        index = IRPhraseIndex(ir)

        self.assertEqual(index.apply_aliases("2 plus 3"), "2 sum 3")
        self.assertEqual(index.apply_aliases("2 plus 3", acting=True), "2 plus 3")
        self.assertEqual(index.candidate_patterns("2 sum 3"), {0: [0]})
        matches = index.matching_patterns("2 sum 3", file=Path("/tmp/visible.def"))
        self.assertEqual([(match.definition, match.pattern) for match in matches], [(0, 0)])
        self.assertEqual(matches[0].match.groupdict(), {"a0": "2", "a1": "3"})
        self.assertEqual(index.matching_patterns("2 sum 3", file=Path("/tmp/other.def")), [])

    def test_expression_parser_builds_language_neutral_nodes(self):
        parser = IRExpressionParser(self.make_ir())
        call = parser.parse('"two" plus "three"')
        self.assertIsInstance(call, IRCall)
        self.assertEqual(call.text, '"two" sum "three"')
        self.assertEqual(call.arguments, [IRLiteral("two"), IRLiteral("three")])
        self.assertEqual(parser.parse("unbound name"), IRName("unbound name"))

    def test_expression_parser_preserves_written_and_kept_arguments(self):
        written_ir = self.make_ir()
        written_ir["definition_records"][0]["argument_mode"] = "written"
        written = IRExpressionParser(written_ir).parse("2 plus 3")
        self.assertEqual(written.arguments, ["2", "3"])

        kept_ir = self.make_ir()
        kept_ir["definition_records"][0]["argument_mode"] = "kept"
        kept = IRExpressionParser(kept_ir, file=Path("/tmp/visible.def")).parse("2 plus 3")
        self.assertEqual(kept.arguments, [Line("2", Path("/tmp/visible.def")),
                                          Line("3", Path("/tmp/visible.def"))])

    def test_expression_evaluation_dispatches_nested_calls_to_kernel(self):
        engine = Execute(output=lambda value: None)
        for source, pattern in (
                ("python A0 plus A1", "A0 plus A1"),
                ("python A0 times A1", "A0 times A1")):
            definition = Definition(source=source, language="python")
            definition.add_patterns(pattern, "A")
            engine.definitions.append(definition)
        parser = IRExpressionParser(lower_program(engine))
        phrase = "2 plus 3 times 4"
        expression = parser.parse(phrase)
        reference = engine._parser.parse(phrase)
        self.assertIsInstance(reference, PythonCall)
        self.assertEqual(engine.definitions.index(reference.definition), expression.definition)
        self.assertIsInstance(reference.arguments[0], PythonLiteral)
        self.assertIsInstance(reference.arguments[1], PythonCall)
        self.assertEqual(reference.arguments[0].value, expression.arguments[0].value)
        self.assertEqual(
            engine.definitions.index(reference.arguments[1].definition),
            expression.arguments[1].definition,
        )

        def call(definition, arguments, text):
            return arguments[0] + arguments[1] if definition == 0 else arguments[0] * arguments[1]

        result = evaluate_expression(expression, lookup={}, call=call)
        self.assertEqual(result, 14)

    def test_duplicate_phrases_follow_scope_then_report_ambiguity(self):
        engine = Execute(output=lambda value: None)
        for file in (Path("/tmp/lib1/main.def"), Path("/tmp/lib2/main.def")):
            definition = Definition(source="python A0 greets", language="python", file=file)
            definition.add_patterns("A0 greets", "A")
            engine.definitions.append(definition)
        index = IRPhraseIndex(lower_program(engine))

        in_scope = index.ranked_matches(
            "Nora greets", scopes=((Path("/tmp/lib2/main.def"),),)
        )
        self.assertEqual([match.definition for match in in_scope], [1])
        self.assertEqual(in_scope[0].ambiguous, ())

        out_of_scope = index.ranked_matches("Nora greets")
        self.assertEqual([match.definition for match in out_of_scope], [0])
        self.assertEqual(
            out_of_scope[0].ambiguous,
            ("/tmp/lib1/main.def", "/tmp/lib2/main.def"),
        )
        reference = engine._parser._ranked("Nora greets")
        self.assertEqual([engine.definitions.index(match.definition) for match in reference], [0])
        self.assertEqual(bool(reference[0].ambiguous), bool(out_of_scope[0].ambiguous))

        scopes = ((Path("/tmp/lib2/main.def"),),)
        engine._scope_base = scopes
        reference = engine._parser._ranked("Nora greets")
        ir_matches = index.ranked_matches("Nora greets", scopes=scopes)
        self.assertEqual([engine.definitions.index(match.definition) for match in reference], [1])
        self.assertEqual([match.definition for match in ir_matches], [1])
        self.assertFalse(reference[0].ambiguous)
        self.assertEqual(ir_matches[0].ambiguous, ())

    def test_longer_fixed_phrase_wins(self):
        engine = Execute(output=lambda value: None)
        for source, pattern in (
                ("python A0 alpha", "A0 alpha"),
                ("python A0 alpha beta", "A0 alpha beta")):
            definition = Definition(source=source, language="python")
            definition.add_patterns(pattern, "A")
            engine.definitions.append(definition)
        index = IRPhraseIndex(lower_program(engine))

        matches = index.ranked_matches("x alpha beta")
        self.assertEqual([(match.definition, match.pattern) for match in matches], [(1, 0)])
        reference = engine._parser._ranked("x alpha beta")
        self.assertEqual(
            [(engine.definitions.index(match.definition), match.pattern_index) for match in reference],
            [(match.definition, match.pattern) for match in matches],
        )

    def test_sentence_phrase_wraps_the_expression_after_it(self):
        engine = Execute(output=lambda value: None)
        inner = Definition(source="python A0 greater than A1", language="python")
        inner.add_patterns("A0 greater than A1", "A")
        outer = Definition(source="python all of A0 are A1", language="python")
        outer.add_patterns("all of A0 are A1", "A")
        outer.argument_mode = "written"
        outer.read_argument = lambda text, read: text
        engine.definitions.extend((inner, outer))
        text = "all of x are 2 greater than 1"
        ir_matches = IRPhraseIndex(lower_program(engine)).ranked_matches(text)
        reference = engine._parser._ranked(text)
        self.assertEqual([match.definition for match in ir_matches], [1])
        self.assertEqual([engine.definitions.index(match.definition) for match in reference], [1])

    def test_rejects_incomplete_phrase_postings(self):
        ir = self.make_ir()
        broken = copy.deepcopy(ir)
        broken["phrase_word_index"].pop("sum", None)
        with self.assertRaises(DefException):
            validate_phrase_index(broken)

    def test_load_ir_checks_optional_manifest_digest(self):
        ir = self.make_ir()
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "program.ir.json"
            path.write_text(json.dumps(ir), encoding="utf-8")
            digest = hashlib.sha256(path.read_bytes()).hexdigest()
            loaded = load_ir(path, expected_sha256=digest)
            self.assertEqual(loaded, ir)
            with self.assertRaises(DefException):
                load_ir(path, expected_sha256="0" * 64)

    def test_compile_writes_loadable_json_sidecar(self):
        with tempfile.TemporaryDirectory() as folder:
            program = Path(folder) / "main.def"
            program.write_text(
                "python A0 sum A1\n    return a[0] + a[1]\n",
                encoding="utf-8",
            )
            artifact = compile_program(str(program))
            self.assertTrue(fresh(artifact))
            ir_path = ir_artifact_for(artifact)
            manifest = json.loads(manifest_for(artifact).read_text(encoding="utf-8"))
            loaded = load_ir(ir_path, expected_sha256=manifest["ir_sha256"])
            self.assertEqual(len(loaded["program_definitions"]), 1)

    def test_language_entry_loads_an_external_adapter(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            library = root / "libraries" / "toy"
            library.mkdir(parents=True)
            (library / "library.toml").write_text(
                'name = "toy"\nversion = "1"\n', encoding="utf-8")
            (library / "main.def").write_text(
                "language toy\n"
                "    editor python\n"
                "    adapter adapter.py:ToyAdapter\n",
                encoding="utf-8",
            )
            (library / "helper.py").write_text(
                "def body_text(definition):\n"
                "    return '\\n'.join(definition.body)\n",
                encoding="utf-8",
            )
            (library / "adapter.py").write_text(
                "from .helper import body_text\n"
                "class ToyAdapter:\n"
                "    version = 'test-1'\n"
                "    host_version = 1\n"
                "    def prepare(self, engine, definition):\n"
                "        return body_text(definition)\n"
                "    def call(self, host, prepared, arguments):\n"
                "        return {'language': host.language, 'argument': host.argument(0), 'body': prepared.strip()}\n"
                "    def release(self, prepared):\n"
                "        pass\n",
                encoding="utf-8",
            )
            program = root / "main.def"
            program.write_text(
                "use toy\n"
                "toy A0 echoed\n"
                "    body from external adapter\n"
                '"hello" echoed\n',
                encoding="utf-8",
            )
            artifact = compile_program(str(program))
            manifest = json.loads(manifest_for(artifact).read_text(encoding="utf-8"))
            self.assertIn(str(library / "helper.py"), manifest["sources"])
            engine = Execute(output=lambda value: None)
            lines = load(artifact, engine)
            results = []
            run_lines(engine, lines, output=results.append)

            self.assertEqual(results, [{
                "language": "toy", "argument": "hello", "body": "body from external adapter",
            }])

    def make_toy_program(self, root):
        """A program using a toy library whose adapter compiles, and one that cannot."""
        for name, extra in (
            ("toy", "    def compile(self, engine, definitions, output_dir):\n"
                    "        return {index: {} for index in range(len(definitions))}\n"
                    "    def load(self, engine, definition, artifact, module_dir):\n"
                    "        return None\n"
                    "    def environment(self):\n"
                    "        import os\n"
                    "        found = os.environ.get('TOY_COMPILER')\n"
                    "        return {'compiler': found} if found else None\n"),
            ("slow", ""),
        ):
            library = root / "libraries" / name
            library.mkdir(parents=True)
            (library / "library.toml").write_text(f'name = "{name}"\nversion = "1"\n', encoding="utf-8")
            (library / "main.def").write_text(
                f"language {name}\n    adapter adapter.py:Adapter\n", encoding="utf-8")
            (library / "adapter.py").write_text(
                "class Adapter:\n"
                "    version = '1'\n"
                "    host_version = 1\n"
                "    def prepare(self, engine, definition):\n"
                "        return None\n"
                "    def call(self, host, prepared, arguments):\n"
                "        return None\n"
                "    def release(self, prepared):\n"
                "        pass\n" + extra, encoding="utf-8")
        program = root / "main.def"
        program.write_text("use toy\nuse slow\ntoy one\n    x\nslow two\n    y\n", encoding="utf-8")
        return program

    def test_manifest_says_how_each_body_runs(self):
        with tempfile.TemporaryDirectory() as folder:
            artifact = compile_program(str(self.make_toy_program(Path(folder).resolve())))
            manifest = json.loads(manifest_for(artifact).read_text(encoding="utf-8"))
            modes = {body["source"]: body["mode"] for body in manifest["bodies"]}

            self.assertEqual(modes, {"one": "compiled", "two": "runtime"})
            self.assertEqual(mode_summary(artifact), [
                "slow: 0 compiled, 1 prepared at run time",
                "toy: 1 compiled, 0 prepared at run time",
            ])

    def test_build_is_stale_after_adapter_inputs_change(self):
        with tempfile.TemporaryDirectory() as folder, patch.dict(os.environ, TOY_COMPILER="1"):
            root = Path(folder).resolve()
            program = self.make_toy_program(root)
            library = root / "libraries" / "toy"
            artifact = compile_program(str(program))
            self.assertTrue(fresh(artifact))

            (library / "__pycache__").mkdir(exist_ok=True)
            (library / "__pycache__" / "adapter.pyc").write_bytes(b"x")
            self.assertTrue(fresh(artifact), "caches are not inputs")
            for name in ("template.rs", "templates/new.py"):
                added = library / name
                added.parent.mkdir(exist_ok=True)
                added.write_text("x", encoding="utf-8")
                self.assertFalse(fresh(artifact), f"added {name}")
                artifact = compile_program(str(program))
                added.write_text("changed", encoding="utf-8")
                os.utime(added, ns=(1, 1))
                self.assertFalse(fresh(artifact), f"changed {name}")
                added.unlink()
                self.assertFalse(fresh(artifact), f"removed {name}")
                artifact = compile_program(str(program))

    def test_build_is_stale_for_another_compiler_or_platform(self):
        with tempfile.TemporaryDirectory() as folder, patch.dict(os.environ, TOY_COMPILER="1"):
            artifact = compile_program(str(self.make_toy_program(Path(folder).resolve())))
            os.environ["TOY_COMPILER"] = "2"
            self.assertFalse(fresh(artifact))
            del os.environ["TOY_COMPILER"]
            self.assertTrue(fresh(artifact), "without a compiler the build is still used")
            with patch("deflang.build.target_platform", return_value="other-cpu"):
                self.assertFalse(fresh(artifact))
                with self.assertRaisesRegex(DefException, "not other-cpu"):
                    load(artifact, Execute(output=lambda value: None))

    def test_host_interface_matches_its_version(self):
        # a failure here means the interface changed: raise HOST_VERSION and update ADAPTERS.md
        self.assertEqual(HOST_VERSION, 1)
        self.assertEqual({name for name in dir(BodyHost) if not name.startswith("_")}, {
            "answer", "argument", "cycle", "file", "get_cycle_state", "get_variable", "language",
            "program", "run", "run_lines", "say", "set_cycle_state", "set_variable", "source",
        })

    def test_adapter_arguments_and_results_are_portable(self):
        received = []

        class Echo:
            version = "1"

            def prepare(self, engine, definition):
                return None

            def call(self, host, prepared, arguments):
                received.append((arguments, [host.argument(index) for index in range(len(arguments))]))
                return arguments

            def release(self, prepared):
                pass

        engine = Execute(output=lambda value: None)
        engine.register_body_adapter("echo", Echo())
        body = Definition(source="echo all", language="echo")
        body.add_line("x", "A")
        given = [Code("a + 1"), Line("say 1", Path("main.def")), (1, [Code("b")]), {"key": 2}]

        result = engine.call(body, given, "echo all")

        expected = [HostCode("a + 1"), HostLine("say 1", "main.def"), [1, [HostCode("b")]], {"key": 2}]
        self.assertEqual(received, [(expected, expected)])
        self.assertIs(type(result[0]), Code)
        self.assertIs(type(result[1]), Line)
        self.assertEqual(result[1].file, Path("main.def"))
        self.assertIs(type(result[2][1][0]), Code)
        with self.assertRaisesRegex(DefException, "cannot cross"):
            engine.call(body, [object()], "echo all")
        self.assertEqual(len(received), 1, "refused before the adapter is called")

    def test_adapter_for_another_host_interface_is_refused(self):
        with tempfile.TemporaryDirectory() as folder:
            program = self.make_toy_program(Path(folder).resolve())
            adapter = Path(folder).resolve() / "libraries" / "slow" / "adapter.py"
            text = adapter.read_text(encoding="utf-8")
            for number, (declared, message) in enumerate((
                    ("", "must declare host_version"),
                    ("    host_version = 2\n", "written for host interface 2"))):
                changed = adapter.with_name(f"adapter{number}.py")
                changed.write_text(text.replace("    host_version = 1\n", declared), encoding="utf-8")
                with self.assertRaisesRegex(DefException, message):
                    load_body_adapter("slow", f"{changed.name}:Adapter", changed.parent)
            artifact = compile_program(str(program))
            with patch("deflang.build.HOST_VERSION", 2):
                self.assertFalse(fresh(artifact))
                with self.assertRaisesRegex(DefException, "compiled for host interface 1"):
                    load(artifact, Execute(output=lambda value: None))

    def test_run_says_when_it_ignores_a_stale_build(self):
        with tempfile.TemporaryDirectory() as folder:
            program = Path(folder).resolve() / "main.def"
            program.write_text("python hello\n    return 1\nhello\n", encoding="utf-8")

            def notices():
                errors = io.StringIO()
                with redirect_stdout(io.StringIO()), redirect_stderr(errors):
                    run_command([str(program)])
                return errors.getvalue()

            self.assertEqual(notices(), "", "no build, nothing to say")
            compile_program(str(program))
            self.assertEqual(notices(), "")
            os.utime(program, ns=(1, 1))
            self.assertIn("is stale: running the sources", notices())

    def test_ir_retains_entries_hooks_and_replacements(self):
        engine = Execute(output=lambda value: None)
        modifier = Entry("modifier", "internal", fields={"visibility": "file"})
        hook_body = Definition(source="python audit hook", language="python")
        modifier.hooks.append(Hook("define", "end", hook_body, "modifier/internal"))
        replaced = Entry("modifier", "old")
        modifier.replaced = replaced
        engine.kernel["modifier"]["internal"] = modifier

        statement = Entry("statement", "report", reading=True)
        statement.does = Definition(source="python report handler", language="python")
        statement.words = Definition(source="python report words", language="python")
        engine.kernel["statement"]["report"] = statement

        ir = lower_program(engine)
        modifier_index = ir["entries"]["modifier"]["internal"]
        modifier_record = ir["entry_records"][modifier_index]
        self.assertEqual(modifier_record["fields"], {"visibility": "file"})
        self.assertEqual(ir["entry_records"][modifier_record["replaced"]]["name"], "old")
        hook_definition = ir["definition_records"][modifier_record["hooks"][0]["definition"]]
        self.assertEqual(hook_definition["source"], "python audit hook")

        statement_record = ir["entry_records"][ir["entries"]["statement"]["report"]]
        self.assertTrue(statement_record["reading"])
        self.assertEqual(
            ir["definition_records"][statement_record["does"]]["source"],
            "python report handler",
        )
        self.assertEqual(
            ir["definition_records"][statement_record["words"]]["source"],
            "python report words",
        )

    @unittest.skipUnless(shutil.which(os.environ.get("RUSTC", "rustc")) and RUST_LIBRARY.is_dir(),
                         "rustc or the deflang-lib Rust adapter is not available")
    def test_aot_rust_body_runs_in_process_from_build(self):
        with tempfile.TemporaryDirectory() as folder:
            rust_library = install_rust_library(folder)
            program = Path(folder) / "main.def"
            program.write_text(
                "use rust\n"
                "rust A0 plus A1\n"
                "    Ok(Value::Int(A0.as_int()? + A1.as_int()?))\n"
                "rust A0 echo\n"
                "    Ok(Value::Text(A0.as_text()?.to_owned()))\n"
                "rust make code\n"
                '    Ok(Value::Code("generated".to_owned()))\n'
                "rust make line\n"
                '    Ok(Value::Line("later".to_owned(), Some("/tmp/source.def".to_owned())))\n'
                "rust host metadata\n"
                '    Ok(Value::Text(format!("{}|{}|{}|{}", host.file()?, host.program()?, host.language()?, host.source()?)))\n'
                "rust A0 echo value\n"
                "    Ok(A0)\n"
                "rust A0 store collection\n"
                '    host.set_variable("nested", &A0)?;\n'
                '    host.variable("nested")\n'
                "rust make collection\n"
                '    Ok(Value::Table(vec![("nested".to_owned(), Value::List(vec![Value::Int(3), Value::Text("three".to_owned())]))]))\n'
                "python A0 doubled\n"
                "    return A0 * 2\n"
                "rust A0 through kernel\n"
                '    host.run(&format!("{} doubled", A0.as_int()?))\n'
                "rust A0 store value\n"
                '    host.set_variable("stored", &A0)?;\n'
                '    host.variable("stored")\n'
                "rust say from rust\n"
                '    host.say(&Value::Text("from Rust".to_owned()))?;\n'
                "    Ok(Value::None)\n"
                "2 plus 3\n"
                '"hello" echo\n'
                "make code\n"
                "make line\n"
                "host metadata\n"
                "make collection\n"
                "7 through kernel\n"
                "12 store value\n"
                "say from rust\n",
                encoding="utf-8",
            )
            artifact = compile_program(str(program))
            self.assertTrue(fresh(artifact))
            manifest = json.loads(manifest_for(artifact).read_text(encoding="utf-8"))
            self.assertIn(str(rust_library / "adapter.py"), manifest["sources"])
            self.assertIn(str(rust_library / "main.def"), manifest["sources"])
            printed = []
            engine = Execute(output=printed.append)
            lines = load(artifact, engine)
            results = []
            run_lines(engine, lines, output=results.append)
            self.assertEqual(results[:4], [
                5, "hello", Code("generated"), Line("later", Path("/tmp/source.def")),
            ])
            self.assertEqual(results[4], f"|{folder}|rust|host metadata")
            self.assertEqual(results[5], {"nested": [3, "three"]})
            self.assertEqual(results[6:], [14, 12])
            echo = next(definition for definition in engine.definitions if definition.source == "A0 echo value")
            self.assertEqual(engine.call(echo, [{"nested": [1, "two"]}], "echo value"),
                             {"nested": [1, "two"]})
            store = next(definition for definition in engine.definitions if definition.source == "A0 store collection")
            self.assertEqual(engine.call(store, [[1, {"two": [3]}]], "store collection"),
                             [1, {"two": [3]}])
            self.assertEqual(printed, ["from Rust"])
            (rust_library / "adapter.py").write_text(
                (rust_library / "adapter.py").read_text(encoding="utf-8") + "\n",
                encoding="utf-8",
            )
            self.assertFalse(fresh(artifact))

    @unittest.skipUnless(shutil.which(os.environ.get("RUSTC", "rustc")) and RUST_LIBRARY.is_dir(),
                         "rustc or the deflang-lib Rust adapter is not available")
    def test_interpreter_prepares_rust_body_once_and_reuses_it(self):
        engine = Execute(output=lambda value: None)
        self.assertNotIn("rust", engine.body_adapters)
        with tempfile.TemporaryDirectory() as folder:
            install_rust_library(folder)
            engine.program_dir = Path(folder)
            engine.run("use rust")
        self.assertIn("rust", engine.body_adapters)
        definition = Definition(source="rust A0 squared", language="rust")
        definition.add_patterns("A0 squared", "A")
        definition.add_line("Ok(Value::Int(A0.as_int()? * A0.as_int()?))", "A")
        engine.definitions.append(definition)

        self.assertEqual(engine.call(definition, [6], "6 squared"), 36)
        cached = engine._prepared_bodies[id(definition)]
        self.assertEqual(engine.call(definition, [7], "7 squared"), 49)
        self.assertIs(engine._prepared_bodies[id(definition)], cached)
        engine.clear_prepared_bodies()

    @unittest.skipUnless(shutil.which(os.environ.get("RUSTC", "rustc")) and RUST_LIBRARY.is_dir(),
                         "rustc or the deflang-lib Rust adapter is not available")
    def test_rust_body_can_read_and_update_active_hook_cycle_state(self):
        engine = Execute(output=lambda value: None)
        with tempfile.TemporaryDirectory() as folder:
            install_rust_library(folder)
            engine.program_dir = Path(folder)
            engine.run("use rust")
        owner = Definition(source="python owner", language="python")
        unused = Definition(source="python unused error hook", language="python")
        owner.hooks.append(Hook("call", "error", unused, "test-owner"))
        body = Definition(source="rust inspect cycle", language="rust")
        body.add_line(
            'let cycle = host.cycle()?.ok_or("there is no active cycle")?;\n'
            'host.set_cycle_state("marker", &Value::Text("ready".to_owned()))?;\n'
            'let marker = host.cycle_state("marker")?;\n'
            'Ok(Value::List(vec![cycle, marker]))',
            "A",
        )

        with engine.cycle("call", definition=owner) as cycle:
            cycle["owner"] = "test-owner"
            info, marker = engine.call(body, [], "inspect cycle")

        self.assertEqual(info["name"], "call")
        self.assertEqual(info["phase"], "body")
        self.assertEqual(info["owner"], "test-owner")
        self.assertEqual(marker, "ready")


if __name__ == "__main__":
    unittest.main()
