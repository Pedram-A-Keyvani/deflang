//! The body interface (../body.h) for Rust: its C layout, and a thin safe face.
#![allow(dead_code)]
use std::ffi::c_void;

pub const VERSION: u32 = 2;
pub const NONE: u32 = 0;
pub const BOOL: u32 = 1;
pub const INT: u32 = 2;
pub const FLOAT: u32 = 3;
pub const TEXT: u32 = 4;
pub const BYTES: u32 = 5;
pub const CODE: u32 = 6;
pub const LINE: u32 = 7;
pub const LIST: u32 = 8;
pub const TABLE: u32 = 9;
pub const OK: i32 = 0;
pub const ERROR: i32 = 1;
pub const CANCELLED: i32 = 2;
pub const UNSUPPORTED: i32 = 3;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Value {
    pub kind: u32,
    pub reserved: u32,
    pub bits: u64,
}

impl Value {
    pub const NONE: Value = Value { kind: NONE, reserved: 0, bits: 0 };
    pub fn boolean(b: bool) -> Value { Value { kind: BOOL, reserved: 0, bits: b as u64 } }
    pub fn int(n: i64) -> Value { Value { kind: INT, reserved: 0, bits: n as u64 } }
    pub fn float(x: f64) -> Value { Value { kind: FLOAT, reserved: 0, bits: x.to_bits() } }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Text {
    pub data: *const u8,
    pub length: usize,
}

impl Text {
    pub fn of(s: &str) -> Text { Text { data: s.as_ptr(), length: s.len() } }
}

pub type Raw = *mut c_void;
type Out = *mut Value;

#[repr(C)]
pub struct Host {
    pub version: u32,
    pub size: u32,
    error: unsafe extern "C" fn(Raw, Out) -> i32,
    fail: unsafe extern "C" fn(Raw, Text),
    retain: unsafe extern "C" fn(Raw, Value),
    release: unsafe extern "C" fn(Raw, Value),
    make_text: unsafe extern "C" fn(Raw, u32, Text, Out) -> i32,
    make_bytes: unsafe extern "C" fn(Raw, *const u8, usize, Out) -> i32,
    make_line: unsafe extern "C" fn(Raw, Text, Text, Out) -> i32,
    make_list: unsafe extern "C" fn(Raw, *const Value, usize, Out) -> i32,
    make_table: unsafe extern "C" fn(Raw, *const Text, *const Value, usize, Out) -> i32,
    text: unsafe extern "C" fn(Raw, Value, *mut Text) -> i32,
    bytes: unsafe extern "C" fn(Raw, Value, *mut Text) -> i32,
    line_file: unsafe extern "C" fn(Raw, Value, *mut Text) -> i32,
    length: unsafe extern "C" fn(Raw, Value, *mut usize) -> i32,
    item: unsafe extern "C" fn(Raw, Value, usize, Out) -> i32,
    entry: unsafe extern "C" fn(Raw, Value, usize, *mut Text, Out) -> i32,
    ints: unsafe extern "C" fn(Raw, Value, *mut i64, usize) -> i32,
    make_ints: unsafe extern "C" fn(Raw, *const i64, usize, Out) -> i32,
    fork: unsafe extern "C" fn(Raw, *mut Raw) -> i32,
    detach: unsafe extern "C" fn(Raw, *mut Raw) -> i32,
    close: unsafe extern "C" fn(Raw),
    cancelled: unsafe extern "C" fn(Raw) -> bool,
    resolve: unsafe extern "C" fn(Raw, u64, Text, *mut u64) -> i32,
    call: unsafe extern "C" fn(Raw, u64, usize, *const Value, Out) -> i32,
    run: unsafe extern "C" fn(Raw, Text, Out) -> i32,
    run_lines: unsafe extern "C" fn(Raw, Text, Out) -> i32,
    answer: unsafe extern "C" fn(Raw, Out) -> i32,
    set_answer: unsafe extern "C" fn(Raw, Value) -> i32,
    variable: unsafe extern "C" fn(Raw, Text, Out) -> i32,
    set_variable: unsafe extern "C" fn(Raw, Text, Value) -> i32,
    say: unsafe extern "C" fn(Raw, Value) -> i32,
    info: unsafe extern "C" fn(Raw, u32, Out) -> i32,
    cycle: unsafe extern "C" fn(Raw, Out) -> i32,
    cycle_state: unsafe extern "C" fn(Raw, Text, Out) -> i32,
    set_cycle_state: unsafe extern "C" fn(Raw, Text, Value) -> i32,
}

/// Why a body or an operation did not succeed.
pub struct Failure {
    pub status: i32,
    pub message: String,
}

impl From<&str> for Failure {
    fn from(message: &str) -> Failure { Failure { status: ERROR, message: message.into() } }
}

/// A context and the host that serves it. It may move to another thread; only one
/// thread uses it at a time, so it is not shared (`Send`, not `Sync`).
pub struct Context {
    host: &'static Host,
    raw: Raw,
    owned: bool, // forked or detached: closed when dropped
}

unsafe impl Send for Context {}

impl Drop for Context {
    fn drop(&mut self) {
        if self.owned { unsafe { (self.host.close)(self.raw) } }
    }
}

/// A value this side owns, released when dropped.
pub struct Owned<'c> {
    context: &'c Context,
    pub value: Value,
}

impl Drop for Owned<'_> {
    fn drop(&mut self) { self.context.release(self.value) }
}

impl<'c> Owned<'c> {
    /// Give the reference away: to a body's result, or to keep.
    pub fn take(self) -> Value {
        let value = self.value;
        std::mem::forget(self);
        value
    }
}

macro_rules! made {
    ($self:ident, $op:ident $(, $argument:expr)*) => {{
        let mut out = Value::NONE;
        $self.check(unsafe { ($self.host.$op)($self.raw $(, $argument)*, &mut out) })?;
        Ok(Owned { context: $self, value: out })
    }};
}

impl Context {
    pub unsafe fn borrowed(host: &'static Host, raw: Raw) -> Context { Context { host, raw, owned: false } }

    fn check(&self, status: i32) -> Result<(), Failure> {
        if status == OK { return Ok(()); }
        let mut out = Value::NONE;
        let mut message = String::new();
        if unsafe { (self.host.error)(self.raw, &mut out) } == OK {
            let mut view = Text::of("");
            if unsafe { (self.host.text)(self.raw, out, &mut view) } == OK {
                message = String::from_utf8_lossy(unsafe { slice(view) }).into_owned();
            }
            self.release(out);
        }
        Err(Failure { status, message })
    }

    pub fn fail(&self, message: &str) { unsafe { (self.host.fail)(self.raw, Text::of(message)) } }
    pub fn retain(&self, v: Value) { unsafe { (self.host.retain)(self.raw, v) } }
    pub fn release(&self, v: Value) { unsafe { (self.host.release)(self.raw, v) } }

    pub fn text_value(&self, s: &str) -> Result<Owned<'_>, Failure> { made!(self, make_text, TEXT, Text::of(s)) }
    pub fn code_value(&self, s: &str) -> Result<Owned<'_>, Failure> { made!(self, make_text, CODE, Text::of(s)) }
    pub fn bytes_value(&self, b: &[u8]) -> Result<Owned<'_>, Failure> { made!(self, make_bytes, b.as_ptr(), b.len()) }
    pub fn line_value(&self, line: &str, file: &str) -> Result<Owned<'_>, Failure> { made!(self, make_line, Text::of(line), Text::of(file)) }
    pub fn list_value(&self, items: &[Value]) -> Result<Owned<'_>, Failure> { made!(self, make_list, items.as_ptr(), items.len()) }
    pub fn table_value(&self, keys: &[&str], values: &[Value]) -> Result<Owned<'_>, Failure> {
        assert_eq!(keys.len(), values.len());
        let keys: Vec<Text> = keys.iter().map(|k| Text::of(k)).collect();
        made!(self, make_table, keys.as_ptr(), values.as_ptr(), values.len())
    }

    pub fn string(&self, v: Value) -> Result<String, Failure> {
        let mut view = Text::of("");
        self.check(unsafe { (self.host.text)(self.raw, v, &mut view) })?;
        Ok(String::from_utf8_lossy(unsafe { slice(view) }).into_owned())
    }
    pub fn int(&self, v: Value) -> Result<i64, Failure> {
        if v.kind == INT { Ok(v.bits as i64) } else { Err("expected an integer".into()) }
    }
    pub fn length(&self, v: Value) -> Result<usize, Failure> {
        let mut n = 0;
        self.check(unsafe { (self.host.length)(self.raw, v, &mut n) })?;
        Ok(n)
    }
    pub fn item(&self, list: Value, i: usize) -> Result<Owned<'_>, Failure> { made!(self, item, list, i) }
    pub fn ints(&self, list: Value) -> Result<Vec<i64>, Failure> {
        let mut into = vec![0; self.length(list)?];
        self.check(unsafe { (self.host.ints)(self.raw, list, into.as_mut_ptr(), into.len()) })?;
        Ok(into)
    }

    fn child(&self, op: unsafe extern "C" fn(Raw, *mut Raw) -> i32) -> Result<Context, Failure> {
        let mut raw: Raw = std::ptr::null_mut();
        self.check(unsafe { op(self.raw, &mut raw) })?;
        Ok(Context { host: self.host, raw, owned: true })
    }
    pub fn fork(&self) -> Result<Context, Failure> { self.child(self.host.fork) }
    pub fn detach(&self) -> Result<Context, Failure> { self.child(self.host.detach) }
    pub fn cancelled(&self) -> bool { unsafe { (self.host.cancelled)(self.raw) } }

    pub fn resolve(&self, from: u64, pattern: &str) -> Result<u64, Failure> {
        let mut phrase = 0;
        self.check(unsafe { (self.host.resolve)(self.raw, from, Text::of(pattern), &mut phrase) })?;
        Ok(phrase)
    }
    pub fn call(&self, phrase: u64, arguments: &[Value]) -> Result<Owned<'_>, Failure> {
        made!(self, call, phrase, arguments.len(), arguments.as_ptr())
    }
    pub fn run(&self, line: &str) -> Result<Owned<'_>, Failure> { made!(self, run, Text::of(line)) }
    pub fn set_answer(&self, v: Value) -> Result<(), Failure> { self.check(unsafe { (self.host.set_answer)(self.raw, v) }) }
    pub fn answer(&self) -> Result<Owned<'_>, Failure> { made!(self, answer) }
    pub fn variable(&self, name: &str) -> Result<Owned<'_>, Failure> { made!(self, variable, Text::of(name)) }
    pub fn set_variable(&self, name: &str, v: Value) -> Result<(), Failure> {
        self.check(unsafe { (self.host.set_variable)(self.raw, Text::of(name), v) })
    }
    pub fn say(&self, v: Value) -> Result<(), Failure> { self.check(unsafe { (self.host.say)(self.raw, v) }) }
    pub fn info(&self, what: u32) -> Result<Owned<'_>, Failure> { made!(self, info, what) }
}

unsafe fn slice<'a>(t: Text) -> &'a [u8] {
    if t.length == 0 { &[] } else { std::slice::from_raw_parts(t.data, t.length) }
}

pub type Body = unsafe extern "C" fn(&'static Host, Raw, usize, *const Value, *mut Value) -> i32;

#[repr(C)]
pub struct BodyEntry {
    pub definition: u64,
    pub body: Body,
}

#[repr(C)]
pub struct Module {
    pub version: u32,
    pub size: u32,
    pub language: Text,
    pub count: usize,
    pub bodies: *const BodyEntry,
    pub start: Option<unsafe extern "C" fn(&'static Host, Raw) -> i32>,
    pub stop: Option<unsafe extern "C" fn(&'static Host, Raw)>,
}

// a module's description never changes once made
unsafe impl Send for Module {}
unsafe impl Sync for Module {}

/// A body's entry point: the Rust function, with its panics and failures kept inside.
#[macro_export]
macro_rules! body {
    ($function:path) => {{
        unsafe extern "C" fn entry(host: &'static $crate::dl::Host, raw: $crate::dl::Raw, count: usize,
                                   arguments: *const $crate::dl::Value, result: *mut $crate::dl::Value) -> i32 {
            let context = $crate::dl::Context::borrowed(host, raw);
            let arguments = if count == 0 { &[][..] } else { std::slice::from_raw_parts(arguments, count) };
            let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                $function(&context, arguments).map(|v| unsafe { result.write(v) })
            }));
            match run {
                Ok(Ok(())) => $crate::dl::OK,
                Ok(Err(failure)) => { context.fail(&failure.message); failure.status }
                Err(_) => { context.fail("the Rust body panicked"); $crate::dl::ERROR }
            }
        }
        entry as $crate::dl::Body
    }};
}
