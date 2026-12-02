"""The native body interface holds up: the harness in native/ with Rust and Go bodies."""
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
GO = shutil.which(os.environ.get("GO", "go"))
GO_ENVIRONMENT = dict(os.environ, GOTOOLCHAIN="local", GOPROXY="off", GOFLAGS="-buildvcs=false")


def _go_works() -> bool:
    if GO is None:
        return False
    done = subprocess.run([GO, "version"], capture_output=True, text=True, timeout=60)
    return done.stdout.startswith("go version")


HAS_C = bool(CC) and os.name == "posix"
HAS_RUST = HAS_C and bool(RUSTC)
HAS_GO = HAS_C and _go_works()


class NativeInterfaceTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(prefix="deflang-native-")
        self.addCleanup(folder.cleanup)
        self.build = Path(folder.name)

    def made(self, *command, cwd=NATIVE, env=None):
        done = subprocess.run([str(part) for part in command], cwd=cwd, env=env,
                              capture_output=True, text=True, timeout=300)
        self.assertEqual(done.returncode, 0, done.stderr)

    def harness(self, *arguments, name="harness", static=()):
        """Build the harness, with `static` libraries linked in, and run it."""
        flags = ["-DSTATIC_MODULES", *static, "-lgcc_s", "-lutil", "-lrt"] if static else []
        program = self.build / name
        if not program.exists():
            self.made(CC, "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", "-pthread", "harness.c",
                      "-o", program, *flags, "-ldl", "-lm")
        done = subprocess.run([str(program), *map(str, arguments)], capture_output=True, text=True, timeout=90)
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr[-2000:])

    def other_version(self):
        module = self.build / "other.so"
        self.made(CC, "-std=c11", "-Wall", "-Wextra", "-Werror", "-shared", "-fPIC", "other_version.c", "-o", module)
        return module

    def rust(self, kind="cdylib", name="rust.so"):
        module = self.build / name
        self.made(RUSTC, "--edition=2021", f"--crate-type={kind}", "-C", "opt-level=3", "rust/bodies.rs", "-o", module)
        return module

    def go(self, mode="c-shared", name="go.so"):
        module = self.build / name
        self.made(GO, "build", f"-buildmode={mode}", "-o", module, ".", cwd=NATIVE / "go", env=GO_ENVIRONMENT)
        return module

    def test_header_is_the_one_in_the_specification(self):
        document = (NATIVE.parent / "NATIVE-INTERFACE.md").read_text(encoding="utf-8")
        written = re.search(r"^```c\n(.*?)^```$", document, re.S | re.M).group(1)
        self.assertIn(written, (NATIVE / "body.h").read_text(encoding="utf-8"))

    @unittest.skipUnless(HAS_RUST, "needs a C compiler and rustc")
    def test_rust_bodies_pass_the_harness(self):
        self.harness("rust", self.rust(), self.other_version())

    @unittest.skipUnless(HAS_GO, "needs a C compiler and Go")
    def test_go_bodies_pass_the_harness(self):
        self.harness("go", self.go(), self.other_version())

    @unittest.skipUnless(HAS_RUST and HAS_GO, "needs a C compiler, rustc and Go")
    def test_rust_and_go_run_together(self):
        self.harness("--together", self.rust(), self.go())

    @unittest.skipUnless(HAS_RUST and HAS_GO and os.uname().sysname == "Linux",
                         "needs Linux, a C compiler, rustc and Go")
    def test_rust_and_go_link_into_one_executable(self):
        libraries = [str(self.go("c-archive", "go.a")), str(self.rust("staticlib", "librust.a"))]
        self.harness("--together", "static", "static", name="linked", static=libraries)


if __name__ == "__main__":
    unittest.main()
