//! deflang-native: the program deflang.native_compile wrote, as a native executable.
//!
//!     deflang-native PROGRAM OUTPUT

mod code;
mod input;
mod types;

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [program, output] = arguments.as_slice() else {
        eprintln!("usage: deflang-native PROGRAM OUTPUT");
        std::process::exit(2);
    };
    if let Err(message) = build(Path::new(program), Path::new(output)) {
        eprintln!("{message}");
        std::process::exit(1);
    }
}

/// The runtime library: $DEFLANG_RUNTIME, or the one built beside this compiler.
fn runtime() -> Result<PathBuf, String> {
    let path = match std::env::var_os("DEFLANG_RUNTIME") {
        Some(path) => PathBuf::from(path),
        None => {
            let own = std::env::current_exe().map_err(|error| error.to_string())?;
            own.with_file_name("libdeflang_runtime.a")
        }
    };
    if path.is_file() {
        Ok(path)
    } else {
        Err(format!("no runtime library at {}", path.display()))
    }
}

fn build(program: &Path, output: &Path) -> Result<(), String> {
    let source = std::fs::read_to_string(program).map_err(|error| format!("{}: {error}", program.display()))?;
    let object = code::compile(&input::read(&source)?)?;
    let object_file = program.with_extension("o");
    std::fs::write(&object_file, object).map_err(|error| error.to_string())?;
    let linker = std::env::var("CC").unwrap_or_else(|_| "cc".into());
    let status = Command::new(&linker)
        .arg(&object_file)
        .arg(runtime()?)
        .args(["-lpthread", "-ldl", "-lm", "-Wl,--gc-sections", "-s", "-o"])
        .arg(output)
        .status()
        .map_err(|error| format!("cannot run the linker {linker}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("the linker {linker} failed"))
    }
}
