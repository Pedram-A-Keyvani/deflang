"""The native body interface holds up: the harness in native/ and its Rust bodies."""
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

NATIVE = Path(__file__).resolve().parents[1] / "native"
CC = shutil.which(os.environ.get("CC", "gcc"))
RUSTC = shutil.which(os.environ.get("RUSTC", "rustc"))


class NativeInterfaceTests(unittest.TestCase):
    def test_header_is_the_one_in_the_specification(self):
        document = (NATIVE.parent / "NATIVE-INTERFACE.md").read_text(encoding="utf-8")
        written = re.search(r"^```c\n(.*?)^```$", document, re.S | re.M).group(1)
        self.assertIn(written, (NATIVE / "body.h").read_text(encoding="utf-8"))

    @unittest.skipUnless(CC and RUSTC and os.name == "posix", "needs a C compiler and rustc")
    def test_rust_bodies_pass_the_harness(self):
        with tempfile.TemporaryDirectory() as folder:
            build = Path(folder)

            def made(*command):
                done = subprocess.run(command, cwd=NATIVE, capture_output=True, text=True, timeout=240)
                self.assertEqual(done.returncode, 0, done.stderr)

            made(CC, "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", "-pthread", "harness.c",
                 "-o", str(build / "harness"), "-ldl", "-lm")
            rust = [RUSTC, "--edition=2021", "--crate-type=cdylib", "-C", "opt-level=3",
                    "--check-cfg", "cfg(other_version)", "rust/bodies.rs"]
            made(*rust, "-o", str(build / "bodies.so"))
            made(*rust, "--cfg", "other_version", "-o", str(build / "other.so"))
            done = subprocess.run([str(build / "harness"), str(build / "bodies.so"), str(build / "other.so")],
                                  capture_output=True, text=True, timeout=90)
            self.assertEqual(done.returncode, 0, done.stdout)


if __name__ == "__main__":
    unittest.main()
