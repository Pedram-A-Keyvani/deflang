"""A native Rust body adapter for the shared def-lang kernel.

Rust bodies are compiled into a shared library and called in-process. The first
ABI supports scalar values plus def-lang Code and Line values, and callbacks for
the common operations provided by BodyHost.
"""
import ctypes
import hashlib
import math
import os
import shutil
import subprocess
import sys
import tempfile
import textwrap
import threading
from dataclasses import dataclass, field
from pathlib import Path

from deflang.definition import SLOT_REGEX, Definition
from deflang.exception import DefException
from deflang.body_host import HostCode, HostLine
from deflang.values import Code, Line

_NONE, _BOOL, _INT, _FLOAT, _TEXT, _BYTES, _CODE, _LINE, _ERROR, _LIST, _TABLE = range(11)
(_HOST_RUN, _HOST_RUN_LINES, _HOST_GET_VAR, _HOST_SET_VAR, _HOST_SAY,
 _HOST_GET_ANSWER, _HOST_SET_ANSWER, _HOST_GET_FILE, _HOST_GET_PROGRAM,
 _HOST_GET_LANGUAGE, _HOST_GET_SOURCE) = range(11)


class _Payload(ctypes.Union):
    _fields_ = [("integer", ctypes.c_int64), ("number", ctypes.c_double), ("pointer", ctypes.c_void_p)]


class _CValue(ctypes.Structure):
    _fields_ = [
        ("tag", ctypes.c_uint32),
        ("reserved", ctypes.c_uint32),
        ("payload", _Payload),
        ("length", ctypes.c_size_t),
        ("aux_pointer", ctypes.c_void_p),
        ("aux_length", ctypes.c_size_t),
    ]


_HostCallback = ctypes.CFUNCTYPE(
    ctypes.c_int, ctypes.c_void_p, ctypes.c_uint32, ctypes.c_void_p, ctypes.c_size_t,
    ctypes.POINTER(_CValue), ctypes.POINTER(_CValue),
)


class _HostApi(ctypes.Structure):
    _fields_ = [("context", ctypes.c_void_p), ("call", _HostCallback)]


@dataclass
class _PreparedRustBody:
    library: ctypes.CDLL
    body_id: int
    temporary_directory: object = None


@dataclass
class _HostCallFrame:
    host: object
    keepalive: list


@dataclass
class _HostCallContext:
    stacks: dict[int, list[_HostCallFrame]] = field(default_factory=dict)
    lock: object = field(default_factory=threading.RLock)

    def push(self, host, keepalive):
        thread_id = threading.get_native_id()
        with self.lock:
            self.stacks.setdefault(thread_id, []).append(_HostCallFrame(host, keepalive))

    def pop(self):
        thread_id = threading.get_native_id()
        with self.lock:
            stack = self.stacks[thread_id]
            stack.pop()
            if not stack:
                del self.stacks[thread_id]

    def current(self):
        with self.lock:
            stack = self.stacks.get(threading.get_native_id())
            return stack[-1] if stack else None


def _rust_source(definitions: list[Definition]) -> str:
    """Generate one cdylib source file with a stable C-compatible value ABI."""
    prelude = r'''
use std::{
    ffi::c_void,
    panic::{catch_unwind, AssertUnwindSafe},
    ptr,
    slice,
    str,
};

const NONE: u32 = 0;
const BOOL: u32 = 1;
const INT: u32 = 2;
const FLOAT: u32 = 3;
const TEXT: u32 = 4;
const BYTES: u32 = 5;
const CODE: u32 = 6;
const LINE: u32 = 7;
const ERROR: u32 = 8;
const LIST: u32 = 9;
const TABLE: u32 = 10;
const HOST_RUN: u32 = 0;
const HOST_RUN_LINES: u32 = 1;
const HOST_GET_VAR: u32 = 2;
const HOST_SET_VAR: u32 = 3;
const HOST_SAY: u32 = 4;
const HOST_GET_ANSWER: u32 = 5;
const HOST_SET_ANSWER: u32 = 6;
const HOST_GET_FILE: u32 = 7;
const HOST_GET_PROGRAM: u32 = 8;
const HOST_GET_LANGUAGE: u32 = 9;
const HOST_GET_SOURCE: u32 = 10;

#[repr(C)]
#[derive(Clone, Copy)]
pub union Payload {
    integer: i64,
    number: f64,
    pointer: *const u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DefValue {
    tag: u32,
    reserved: u32,
    payload: Payload,
    length: usize,
    aux_pointer: *const u8,
    aux_length: usize,
}

#[derive(Clone, Debug)]
pub enum Value {
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    Bytes(Vec<u8>),
    Code(String),
    Line(String, Option<String>),
    Error(String),
    List(Vec<Value>),
    Table(Vec<(String, Value)>),
}

impl Value {
    pub fn as_int(&self) -> Result<i64, String> {
        match self { Value::Int(value) => Ok(*value), _ => Err("expected an integer".into()) }
    }
    pub fn as_float(&self) -> Result<f64, String> {
        match self {
            Value::Int(value) => Ok(*value as f64),
            Value::Float(value) => Ok(*value),
            _ => Err("expected a number".into()),
        }
    }
    pub fn as_text(&self) -> Result<&str, String> {
        match self {
            Value::Text(value) | Value::Code(value) | Value::Line(value, _) => Ok(value),
            _ => Err("expected text".into()),
        }
    }
    pub fn as_bool(&self) -> Result<bool, String> {
        match self { Value::Bool(value) => Ok(*value), _ => Err("expected a boolean".into()) }
    }

    fn borrowed(&self) -> DefValue {
        let mut result = DefValue { tag: NONE, reserved: 0, payload: Payload { integer: 0 }, length: 0, aux_pointer: ptr::null(), aux_length: 0 };
        match self {
            Value::None => {},
            Value::Bool(value) => { result.tag = BOOL; result.payload = Payload { integer: *value as i64 }; },
            Value::Int(value) => { result.tag = INT; result.payload = Payload { integer: *value }; },
            Value::Float(value) => { result.tag = FLOAT; result.payload = Payload { number: *value }; },
            Value::Text(value) => { result.tag = TEXT; result.payload = Payload { pointer: value.as_ptr() }; result.length = value.len(); },
            Value::Bytes(value) => { result.tag = BYTES; result.payload = Payload { pointer: value.as_ptr() }; result.length = value.len(); },
            Value::Code(value) => { result.tag = CODE; result.payload = Payload { pointer: value.as_ptr() }; result.length = value.len(); },
            Value::Line(value, file) => {
                result.tag = LINE; result.payload = Payload { pointer: value.as_ptr() }; result.length = value.len();
                if let Some(file) = file { result.aux_pointer = file.as_ptr(); result.aux_length = file.len(); }
            },
            Value::Error(value) => { result.tag = ERROR; result.payload = Payload { pointer: value.as_ptr() }; result.length = value.len(); },
            Value::List(_) | Value::Table(_) => {
                let message = b"nested values cannot be passed to this host call yet";
                result.tag = ERROR; result.payload = Payload { pointer: message.as_ptr() }; result.length = message.len();
            },
        }
        result
    }
}

pub struct Args { values: Vec<Value> }

impl Args {
    pub fn len(&self) -> usize { self.values.len() }
    pub fn value(&self, index: usize) -> Result<Value, String> {
        self.values.get(index).cloned().ok_or_else(|| format!("body has no argument A{}", index))
    }
    pub fn int(&self, index: usize) -> Result<i64, String> { self.value(index)?.as_int() }
    pub fn float(&self, index: usize) -> Result<f64, String> { self.value(index)?.as_float() }
    pub fn text(&self, index: usize) -> Result<String, String> {
        Ok(self.value(index)?.as_text()?.to_owned())
    }
}

type HostCallback = unsafe extern "C" fn(
    *mut c_void, u32, *const u8, usize, *const DefValue, *mut DefValue
) -> i32;

#[repr(C)]
pub struct HostApi { context: *mut c_void, call: Option<HostCallback> }

pub struct Host<'a> { api: &'a HostApi }

fn encode_argument(value: &Value, nested: &mut Vec<Vec<DefValue>>) -> DefValue {
    match value {
        Value::List(values) => {
            let items: Vec<DefValue> = values.iter().map(|item| encode_argument(item, nested)).collect();
            let mut result = DefValue { tag: LIST, reserved: 0, payload: Payload { integer: 0 }, length: items.len(), aux_pointer: ptr::null(), aux_length: 0 };
            result.payload = Payload { pointer: items.as_ptr() as *const u8 };
            nested.push(items);
            result
        }
        Value::Table(entries) => {
            let mut items = Vec::with_capacity(entries.len() * 2);
            for (key, value) in entries {
                items.push(DefValue { tag: TEXT, reserved: 0, payload: Payload { pointer: key.as_ptr() }, length: key.len(), aux_pointer: ptr::null(), aux_length: 0 });
                items.push(encode_argument(value, nested));
            }
            let mut result = DefValue { tag: TABLE, reserved: 0, payload: Payload { integer: 0 }, length: entries.len(), aux_pointer: ptr::null(), aux_length: 0 };
            result.payload = Payload { pointer: items.as_ptr() as *const u8 };
            nested.push(items);
            result
        }
        _ => value.borrowed(),
    }
}

impl Host<'_> {
    fn invoke(&self, operation: u32, key: Option<&str>, value: Option<&Value>) -> Result<Value, String> {
        let callback = self.api.call.ok_or_else(|| "def-lang host callback is unavailable".to_owned())?;
        let key = key.unwrap_or("").as_bytes();
        let mut nested = Vec::new();
        let borrowed = value.map(|value| encode_argument(value, &mut nested));
        let value_pointer = borrowed.as_ref().map_or(ptr::null(), |value| value as *const DefValue);
        let mut output = DefValue { tag: NONE, reserved: 0, payload: Payload { integer: 0 }, length: 0, aux_pointer: ptr::null(), aux_length: 0 };
        let status = unsafe {
            callback(self.api.context, operation, key.as_ptr(), key.len(), value_pointer, &mut output)
        };
        match unsafe { decode(&output)? } {
            Value::Error(error) => Err(error),
            value if status == 0 => Ok(value),
            _ => Err(format!("def-lang host operation {} failed", operation)),
        }
    }

    pub fn run(&self, phrase: &str) -> Result<Value, String> { self.invoke(HOST_RUN, Some(phrase), None) }
    pub fn run_lines(&self, lines: &str) -> Result<Value, String> { self.invoke(HOST_RUN_LINES, Some(lines), None) }
    pub fn variable(&self, name: &str) -> Result<Value, String> { self.invoke(HOST_GET_VAR, Some(name), None) }
    pub fn set_variable(&self, name: &str, value: &Value) -> Result<(), String> {
        self.invoke(HOST_SET_VAR, Some(name), Some(value)).map(|_| ())
    }
    pub fn say(&self, value: &Value) -> Result<(), String> {
        self.invoke(HOST_SAY, None, Some(value)).map(|_| ())
    }
    pub fn answer(&self) -> Result<Value, String> { self.invoke(HOST_GET_ANSWER, None, None) }
    pub fn set_answer(&self, value: &Value) -> Result<(), String> {
        self.invoke(HOST_SET_ANSWER, None, Some(value)).map(|_| ())
    }
    pub fn file(&self) -> Result<String, String> { self.invoke(HOST_GET_FILE, None, None)?.as_text().map(str::to_owned) }
    pub fn program(&self) -> Result<String, String> { self.invoke(HOST_GET_PROGRAM, None, None)?.as_text().map(str::to_owned) }
    pub fn language(&self) -> Result<String, String> { self.invoke(HOST_GET_LANGUAGE, None, None)?.as_text().map(str::to_owned) }
    pub fn source(&self) -> Result<String, String> { self.invoke(HOST_GET_SOURCE, None, None)?.as_text().map(str::to_owned) }
}

unsafe fn read_bytes(pointer: *const u8, length: usize) -> Result<Vec<u8>, String> {
    if length == 0 { return Ok(Vec::new()); }
    if pointer.is_null() { return Err("null byte pointer in def-lang value".into()); }
    Ok(slice::from_raw_parts(pointer, length).to_vec())
}

unsafe fn decode(value: &DefValue) -> Result<Value, String> {
    match value.tag {
        NONE => Ok(Value::None),
        BOOL => Ok(Value::Bool(value.payload.integer != 0)),
        INT => Ok(Value::Int(value.payload.integer)),
        FLOAT => Ok(Value::Float(value.payload.number)),
        TEXT => Ok(Value::Text(String::from_utf8(read_bytes(value.payload.pointer, value.length)?).map_err(|e| e.to_string())?)),
        BYTES => Ok(Value::Bytes(read_bytes(value.payload.pointer, value.length)?)),
        CODE => Ok(Value::Code(String::from_utf8(read_bytes(value.payload.pointer, value.length)?).map_err(|e| e.to_string())?)),
        LINE => {
            let text = String::from_utf8(read_bytes(value.payload.pointer, value.length)?).map_err(|e| e.to_string())?;
            let file = if value.aux_pointer.is_null() { None } else {
                Some(String::from_utf8(read_bytes(value.aux_pointer, value.aux_length)?).map_err(|e| e.to_string())?)
            };
            Ok(Value::Line(text, file))
        }
        ERROR => Ok(Value::Error(String::from_utf8(read_bytes(value.payload.pointer, value.length)?).map_err(|e| e.to_string())?)),
        LIST => {
            if value.length > 0 && value.payload.pointer.is_null() { return Err("null list pointer in def-lang value".into()); }
            let raw = if value.length == 0 { &[][..] } else { slice::from_raw_parts(value.payload.pointer as *const DefValue, value.length) };
            Ok(Value::List(raw.iter().map(|item| decode(item)).collect::<Result<Vec<_>, _>>()?))
        }
        TABLE => {
            if value.length > 0 && value.payload.pointer.is_null() { return Err("null table pointer in def-lang value".into()); }
            let raw = if value.length == 0 { &[][..] } else { slice::from_raw_parts(value.payload.pointer as *const DefValue, value.length * 2) };
            let mut entries = Vec::with_capacity(value.length);
            for pair in raw.chunks_exact(2) {
                let key = match decode(&pair[0])? { Value::Text(key) => key, _ => return Err("table keys must be text".into()) };
                entries.push((key, decode(&pair[1])?));
            }
            Ok(Value::Table(entries))
        }
        _ => Err(format!("unsupported def-lang value tag {}", value.tag)),
    }
}

fn leak_bytes(bytes: Vec<u8>) -> (*const u8, usize) {
    let length = bytes.len();
    (Box::into_raw(bytes.into_boxed_slice()) as *const u8, length)
}

fn encode(value: Value) -> DefValue {
    let mut result = DefValue { tag: NONE, reserved: 0, payload: Payload { integer: 0 }, length: 0, aux_pointer: ptr::null(), aux_length: 0 };
    match value {
        Value::None => {},
        Value::Bool(value) => { result.tag = BOOL; result.payload = Payload { integer: value as i64 }; },
        Value::Int(value) => { result.tag = INT; result.payload = Payload { integer: value }; },
        Value::Float(value) => { result.tag = FLOAT; result.payload = Payload { number: value }; },
        Value::Text(value) => { result.tag = TEXT; let (p, n) = leak_bytes(value.into_bytes()); result.payload = Payload { pointer: p }; result.length = n; },
        Value::Bytes(value) => { result.tag = BYTES; let (p, n) = leak_bytes(value); result.payload = Payload { pointer: p }; result.length = n; },
        Value::Code(value) => { result.tag = CODE; let (p, n) = leak_bytes(value.into_bytes()); result.payload = Payload { pointer: p }; result.length = n; },
        Value::Line(value, file) => {
            result.tag = LINE;
            let (p, n) = leak_bytes(value.into_bytes()); result.payload = Payload { pointer: p }; result.length = n;
            if let Some(file) = file { let (p, n) = leak_bytes(file.into_bytes()); result.aux_pointer = p; result.aux_length = n; }
        },
        Value::Error(value) => { result.tag = ERROR; let (p, n) = leak_bytes(value.into_bytes()); result.payload = Payload { pointer: p }; result.length = n; },
        Value::List(values) => {
            let items: Vec<DefValue> = values.into_iter().map(encode).collect();
            result.tag = LIST; result.length = items.len();
            result.payload = Payload { pointer: Box::into_raw(items.into_boxed_slice()) as *const u8 };
        },
        Value::Table(entries) => {
            let mut items = Vec::with_capacity(entries.len() * 2);
            for (key, value) in entries { items.push(encode(Value::Text(key))); items.push(encode(value)); }
            result.tag = TABLE; result.length = items.len() / 2;
            result.payload = Payload { pointer: Box::into_raw(items.into_boxed_slice()) as *const u8 };
        },
    }
    result
}

unsafe fn free_bytes(pointer: *const u8, length: usize) {
    if !pointer.is_null() {
        let slice = ptr::slice_from_raw_parts_mut(pointer as *mut u8, length);
        drop(Box::from_raw(slice));
    }
}

unsafe fn free_values(pointer: *const u8, length: usize) {
    if pointer.is_null() { return; }
    let values = ptr::slice_from_raw_parts_mut(pointer as *mut DefValue, length);
    for value in &mut *values { deflang_free_value(value); }
    drop(Box::from_raw(values));
}

'''
    functions = []
    for index, definition in enumerate(definitions):
        body = textwrap.dedent("\n".join(definition.body)).strip()
        body = SLOT_REGEX.sub(lambda match: f"A{match.group(1)}", body)
        slots = sorted({int(value) for value in SLOT_REGEX.findall("\n".join(definition.body))})
        locals_ = "\n".join(f"    let A{slot} = args.value({slot})?;" for slot in slots)
        functions.append(
            f"#[allow(non_snake_case)]\nfn body_{index}(args: &Args, host: &Host) -> Result<Value, String> {{\n"
            f"{locals_}\n{textwrap.indent(body, '    ')}\n}}\n"
        )

    dispatcher = "\n".join(
        f"        {index} => body_{index}(&args, &host)," for index in range(len(definitions))
    )
    ending = r'''
#[no_mangle]
pub unsafe extern "C" fn deflang_call(
    body_id: usize, raw_args: *const DefValue, count: usize,
    host_api: *const HostApi, output: *mut DefValue
) -> i32 {
    if output.is_null() || host_api.is_null() || (count > 0 && raw_args.is_null()) { return 1; }
    let run = catch_unwind(AssertUnwindSafe(|| -> Result<Value, String> {
        let raw = if count == 0 { &[][..] } else { slice::from_raw_parts(raw_args, count) };
        let mut values = Vec::with_capacity(count);
        for value in raw { values.push(decode(value)?); }
        let args = Args { values };
        let host = Host { api: &*host_api };
        match body_id {
__DISPATCH__
            _ => Err(format!("unknown Rust body {}", body_id)),
        }
    }));
    let value = match run {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => Value::Error(error),
        Err(_) => Value::Error("Rust body panicked".into()),
    };
    output.write(encode(value));
    0
}

#[no_mangle]
pub unsafe extern "C" fn deflang_free_value(value: *mut DefValue) {
    if value.is_null() { return; }
    let value = &mut *value;
    match value.tag {
        TEXT | BYTES | CODE | ERROR => free_bytes(value.payload.pointer, value.length),
        LINE => {
            free_bytes(value.payload.pointer, value.length);
            free_bytes(value.aux_pointer, value.aux_length);
        },
        LIST => free_values(value.payload.pointer, value.length),
        TABLE => free_values(value.payload.pointer, value.length * 2),
        _ => {},
    }
    *value = DefValue { tag: NONE, reserved: 0, payload: Payload { integer: 0 }, length: 0, aux_pointer: ptr::null(), aux_length: 0 };
}
'''.replace("__DISPATCH__", dispatcher)
    return prelude + "\n".join(functions) + ending


class RustBodyAdapter:
    """Compile Rust definition bodies to one shared library per build."""

    version = "2"

    def __init__(self):
        self._libraries: dict[str, ctypes.CDLL] = {}
        self._host_callback = _HostCallback(self._dispatch_host_call)
        self._host_context = _HostCallContext()
        self._host_context_holder = ctypes.py_object(self._host_context)
        context_pointer = ctypes.cast(ctypes.pointer(self._host_context_holder), ctypes.c_void_p)
        self._host_api = _HostApi(context_pointer, self._host_callback)

    @staticmethod
    def _compiler() -> str:
        requested = os.environ.get("RUSTC", "rustc")
        compiler = shutil.which(requested)
        if compiler is None:
            raise DefException("Rust bodies need rustc; install Rust or set RUSTC to its path")
        return compiler

    @staticmethod
    def _suffix() -> str:
        if sys.platform == "win32":
            return ".dll"
        if sys.platform == "darwin":
            return ".dylib"
        return ".so"

    def _compile(self, definitions: list[Definition], output_dir: Path) -> str:
        output_dir.mkdir(parents=True, exist_ok=True)
        source = _rust_source(definitions)
        digest = hashlib.sha256(source.encode("utf-8")).hexdigest()[:16]
        library_name = f"libdeflang_bodies_{digest}{self._suffix()}"
        source_path = output_dir / f"deflang_bodies_{digest}.rs"
        library_path = output_dir / library_name
        source_path.write_text(source, encoding="utf-8")
        command = [self._compiler(), "--edition=2021", "--crate-type=cdylib", "-C", "opt-level=3",
                   str(source_path), "-o", str(library_path)]
        result = subprocess.run(command, capture_output=True, text=True)
        if result.returncode:
            detail = result.stderr.strip() or result.stdout.strip() or f"exit status {result.returncode}"
            raise DefException(f"Rust body compilation failed:\n{detail}")
        return library_name

    def compile(self, engine, definitions: list[Definition], output_dir: Path) -> dict:
        """Build the group's Rust bodies and return their local artifact references."""
        library = self._compile(definitions, output_dir)
        relative_library = (Path(output_dir.name) / library).as_posix()
        return {index: {"library": relative_library, "body_id": index}
                for index in range(len(definitions))}

    def prepare(self, engine, definition: Definition):
        temporary = tempfile.TemporaryDirectory(prefix="deflang-rust-")
        try:
            library_name = self._compile([definition], Path(temporary.name))
            prepared = self._load(Path(temporary.name), {"library": library_name, "body_id": 0})
            prepared.temporary_directory = temporary
            return prepared
        except BaseException:
            temporary.cleanup()
            raise

    def load(self, engine, definition: Definition, artifact: dict, module_dir: Path):
        return self._load(module_dir, artifact)

    def _load(self, module_dir: Path, artifact: dict) -> _PreparedRustBody:
        library_path = (Path(module_dir) / artifact["library"]).resolve()
        key = str(library_path)
        library = self._libraries.get(key)
        if library is None:
            if not library_path.is_file():
                raise DefException(f"compiled Rust body library is missing: {library_path}")
            try:
                library = ctypes.CDLL(str(library_path))
            except OSError as error:
                raise DefException(f"cannot load Rust body library {library_path}: {error}") from None
            library.deflang_call.argtypes = [
                ctypes.c_size_t, ctypes.POINTER(_CValue), ctypes.c_size_t,
                ctypes.POINTER(_HostApi), ctypes.POINTER(_CValue),
            ]
            library.deflang_call.restype = ctypes.c_int
            library.deflang_free_value.argtypes = [ctypes.POINTER(_CValue)]
            library.deflang_free_value.restype = None
            self._libraries[key] = library
        return _PreparedRustBody(library, int(artifact["body_id"]))

    def call(self, host, prepared: _PreparedRustBody, arguments: list):
        keepalive = []
        count = len(arguments)
        raw_arguments = (_CValue * max(count, 1))()
        for index, value in enumerate(arguments):
            raw_arguments[index] = self._encode(value, keepalive)
        result = _CValue()
        self._host_context.push(host, keepalive)
        try:
            status = prepared.library.deflang_call(
                prepared.body_id, raw_arguments, count, ctypes.byref(self._host_api), ctypes.byref(result)
            )
            if status != 0:
                raise DefException(f"Rust body call failed with status {status}")
            return self._decode(result)
        finally:
            prepared.library.deflang_free_value(ctypes.byref(result))
            self._host_context.pop()

    def release(self, prepared: _PreparedRustBody) -> None:
        if prepared.temporary_directory is not None:
            prepared.temporary_directory.cleanup()

    @staticmethod
    def _owned_bytes(value: bytes, keepalive: list):
        buffer = ctypes.create_string_buffer(value)
        keepalive.append(buffer)
        return ctypes.cast(buffer, ctypes.c_void_p).value

    def _encode(self, value, keepalive: list) -> _CValue:
        result = _CValue()
        if isinstance(value, (Code, HostCode)):
            text = value.text if isinstance(value, HostCode) else str(value)
            encoded = text.encode("utf-8")
            payload = self._owned_bytes(encoded, keepalive)
            result.tag, result.payload.pointer, result.length = _CODE, payload, len(encoded)
        elif isinstance(value, (Line, HostLine)):
            text = value.text if isinstance(value, HostLine) else str(value)
            file = value.file
            encoded = text.encode("utf-8")
            payload = self._owned_bytes(encoded, keepalive)
            result.tag, result.payload.pointer, result.length = _LINE, payload, len(encoded)
            if file is not None:
                file_bytes = str(file).encode("utf-8")
                result.aux_pointer = self._owned_bytes(file_bytes, keepalive)
                result.aux_length = len(file_bytes)
        elif value is None:
            result.tag = _NONE
        elif type(value) is bool:
            result.tag, result.payload.integer = _BOOL, int(value)
        elif type(value) is int:
            if not -(2 ** 63) <= value < 2 ** 63:
                raise DefException("Rust bodies accept integers in the signed 64-bit range")
            result.tag, result.payload.integer = _INT, value
        elif type(value) is float:
            if not math.isfinite(value):
                raise DefException("Rust bodies do not accept non-finite numbers")
            result.tag, result.payload.number = _FLOAT, value
        elif type(value) is str:
            encoded = value.encode("utf-8")
            result.tag, result.payload.pointer, result.length = _TEXT, self._owned_bytes(encoded, keepalive), len(encoded)
        elif type(value) is bytes:
            result.tag, result.payload.pointer, result.length = _BYTES, self._owned_bytes(value, keepalive), len(value)
        elif isinstance(value, (list, tuple)):
            raw_items = (_CValue * max(len(value), 1))()
            for index, item in enumerate(value):
                raw_items[index] = self._encode(item, keepalive)
            keepalive.append(raw_items)
            result.tag, result.payload.pointer, result.length = _LIST, ctypes.cast(raw_items, ctypes.c_void_p).value, len(value)
        elif isinstance(value, dict):
            raw_items = (_CValue * max(len(value) * 2, 1))()
            for index, (key, item) in enumerate(value.items()):
                if type(key) is not str:
                    raise DefException("Rust body tables must have text keys")
                raw_items[index * 2] = self._encode(key, keepalive)
                raw_items[index * 2 + 1] = self._encode(item, keepalive)
            keepalive.append(raw_items)
            result.tag, result.payload.pointer, result.length = _TABLE, ctypes.cast(raw_items, ctypes.c_void_p).value, len(value)
        else:
            raise DefException(f"Rust bodies do not support {type(value).__name__} arguments yet")
        return result

    def _encode_error(self, error, keepalive: list) -> _CValue:
        encoded = str(error).encode("utf-8", errors="replace")
        result = _CValue()
        result.tag = _ERROR
        result.payload.pointer = self._owned_bytes(encoded, keepalive)
        result.length = len(encoded)
        return result

    def _dispatch_host_call(self, context_pointer, operation, key_pointer, key_length,
                            raw_value_pointer, output_pointer):
        if not output_pointer:
            return 1
        try:
            host_context = ctypes.cast(
                context_pointer, ctypes.POINTER(ctypes.py_object)
            ).contents.value
            context = host_context.current()
            if context is None:
                raise DefException("Rust body called def-lang outside an active body call")
            key = (ctypes.string_at(key_pointer, key_length).decode("utf-8")
                   if key_length else "")
            value = self._decode(raw_value_pointer.contents) if raw_value_pointer else None
            host = context.host
            if operation == _HOST_RUN:
                result = host.run(key)
            elif operation == _HOST_RUN_LINES:
                result = host.run_lines(key)
            elif operation == _HOST_GET_VAR:
                result = host.get_variable(key)
            elif operation == _HOST_SET_VAR:
                host.set_variable(key, value)
                result = None
            elif operation == _HOST_SAY:
                host.say(value)
                result = None
            elif operation == _HOST_GET_ANSWER:
                result = host.answer
            elif operation == _HOST_SET_ANSWER:
                host.answer = value
                result = None
            elif operation == _HOST_GET_FILE:
                result = host.file
            elif operation == _HOST_GET_PROGRAM:
                result = host.program
            elif operation == _HOST_GET_LANGUAGE:
                result = host.language
            elif operation == _HOST_GET_SOURCE:
                result = host.source
            else:
                raise DefException(f"unknown Rust host operation {operation}")
            output_pointer[0] = self._encode(result, context.keepalive)
            return 0
        except Exception as error:
            try:
                context = ctypes.cast(
                    context_pointer, ctypes.POINTER(ctypes.py_object)
                ).contents.value
                frame = context.current()
                if frame is None:
                    return 1
                output_pointer[0] = self._encode_error(error, frame.keepalive)
            except Exception:
                return 1
            return 1

    @staticmethod
    def _decode(value: _CValue):
        if value.tag == _NONE:
            return None
        if value.tag == _BOOL:
            return bool(value.payload.integer)
        if value.tag == _INT:
            return value.payload.integer
        if value.tag == _FLOAT:
            if not math.isfinite(value.payload.number):
                raise DefException("Rust body returned a non-finite number")
            return value.payload.number
        if value.tag == _LIST:
            if value.length and not value.payload.pointer:
                raise DefException("Rust body returned a list with a null pointer")
            items = ctypes.cast(value.payload.pointer, ctypes.POINTER(_CValue))
            return [RustBodyAdapter._decode(items[index]) for index in range(value.length)]
        if value.tag == _TABLE:
            if value.length and not value.payload.pointer:
                raise DefException("Rust body returned a table with a null pointer")
            items = ctypes.cast(value.payload.pointer, ctypes.POINTER(_CValue))
            result = {}
            for index in range(value.length):
                key = RustBodyAdapter._decode(items[index * 2])
                if type(key) is not str:
                    raise DefException("Rust body returned a table with a non-text key")
                result[key] = RustBodyAdapter._decode(items[index * 2 + 1])
            return result
        raw = ctypes.string_at(value.payload.pointer, value.length) if value.length else b""
        if value.tag == _TEXT:
            return raw.decode("utf-8")
        if value.tag == _BYTES:
            return raw
        if value.tag == _CODE:
            return Code(raw.decode("utf-8"))
        if value.tag == _LINE:
            file = (ctypes.string_at(value.aux_pointer, value.aux_length).decode("utf-8")
                    if value.aux_pointer else None)
            return Line(raw.decode("utf-8"), Path(file) if file is not None else None)
        if value.tag == _ERROR:
            raise DefException(f"Rust body failed: {raw.decode('utf-8', errors='replace')}")
        raise DefException(f"Rust body returned unknown value tag {value.tag}")
