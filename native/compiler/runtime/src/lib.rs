//! The runtime of a compiled def-lang program.
//!
//! The compiled code does whole-number arithmetic and comparisons itself and calls
//! here for everything else. What a word gives, how a value prints and what an
//! error says follow the Python kernel and the library's Python bodies.
//!
//! No value owns memory yet: texts are the program's own, and a range is its two
//! ends. Texts made while running and lists need memory management first.

use std::cmp::Ordering;
use std::io::Write;
use std::sync::{Mutex, OnceLock};

pub const NONE: u64 = 0;
pub const BOOL: u64 = 1;
pub const INT: u64 = 2;
pub const FLOAT: u64 = 3;
pub const TEXT: u64 = 4; // x: its index in the texts
pub const RANGE: u64 = 5; // x, y: the first and last number, both included
pub const ERROR: u64 = 6; // no value: the error's message has been set

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Value {
    tag: u64,
    x: u64,
    y: u64,
}

impl Value {
    const FAILED: Value = Value { tag: ERROR, x: 0, y: 0 };
    fn int(n: i64) -> Value {
        Value { tag: INT, x: n as u64, y: 0 }
    }
    fn float(f: f64) -> Value {
        Value { tag: FLOAT, x: f.to_bits(), y: 0 }
    }
    fn boolean(b: bool) -> Value {
        Value { tag: BOOL, x: b as u64, y: 0 }
    }
}

/// A text of the program, with what Python says about it worked out at build time.
struct Text {
    text: String,
    repr: String,
    code: String,
    number: Written,
}

/// What a text is as a number.
#[derive(Clone, Copy)]
enum Written {
    No,
    TooBig,
    Number(Number),
}

#[derive(Clone, Copy)]
enum Number {
    Int(i64),
    Float(f64),
}

enum Segment {
    Text(String),
    Parameter(usize),
}

struct Program {
    texts: Vec<Text>,
    sites: Vec<Vec<Segment>>,
}

static PROGRAM: OnceLock<Program> = OnceLock::new();
static FAILURE: Mutex<String> = Mutex::new(String::new());

fn program() -> &'static Program {
    PROGRAM.get().expect("rt_init has not run")
}

fn unhex(word: &str) -> String {
    let digits = &word.as_bytes()[1..];
    let bytes = digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect();
    String::from_utf8(bytes).unwrap()
}

/// # Safety
/// `tables` points to `length` bytes: the texts and sites the compiler embedded.
#[no_mangle]
pub unsafe extern "C" fn rt_init(tables: *const u8, length: u64) {
    let tables = std::str::from_utf8(std::slice::from_raw_parts(tables, length as usize)).unwrap();
    let mut words = tables.split_ascii_whitespace();
    let mut next = move || words.next().expect("the tables end early");
    assert_eq!(next(), "texts");
    let count: usize = next().parse().unwrap();
    let texts = (0..count)
        .map(|_| {
            let (text, repr, code) = (unhex(next()), unhex(next()), unhex(next()));
            let (kind, bits) = (next(), next());
            let number = match kind {
                "int" => Written::Number(Number::Int(bits.parse().unwrap())),
                "float" => Written::Number(Number::Float(f64::from_bits(bits.parse::<i64>().unwrap() as u64))),
                "big" => Written::TooBig,
                _ => Written::No,
            };
            Text { text, repr, code, number }
        })
        .collect();
    assert_eq!(next(), "sites");
    let count: usize = next().parse().unwrap();
    let sites = (0..count)
        .map(|_| {
            let length: usize = next().parse().unwrap();
            (0..length)
                .map(|_| match next() {
                    "p" => Segment::Parameter(next().parse().unwrap()),
                    _ => Segment::Text(unhex(next())),
                })
                .collect()
        })
        .collect();
    let _ = PROGRAM.set(Program { texts, sites });
}

// ------------------------------------------------------------ how values print

/// A float as Python's repr writes it: both give the shortest digits that read back.
fn float_repr(f: f64) -> String {
    if f.is_nan() {
        return "nan".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "inf".into() } else { "-inf".into() };
    }
    let scientific = format!("{:e}", f);
    let (mantissa, exponent) = scientific.split_once('e').unwrap();
    let exponent: i32 = exponent.parse().unwrap();
    if !(-4..16).contains(&exponent) {
        let sign = if exponent < 0 { '-' } else { '+' };
        return format!("{mantissa}e{sign}{:02}", exponent.abs());
    }
    let plain = format!("{}", f);
    if plain.contains('.') {
        plain
    } else {
        plain + ".0"
    }
}

fn range_repr(first: i64, last: i64) -> String {
    // written out as the list it is; a very long one takes the memory its text needs
    let step: i64 = if last >= first { 1 } else { -1 };
    let mut out = String::from("[");
    let mut n = first;
    loop {
        out += &n.to_string();
        if n == last {
            break;
        }
        out += ", ";
        n += step;
    }
    out + "]"
}

/// Python's str(value): how a line's value is shown.
fn shown(v: Value) -> String {
    match v.tag {
        NONE => "None".into(),
        BOOL => if v.x != 0 { "True".into() } else { "False".into() },
        INT => (v.x as i64).to_string(),
        FLOAT => float_repr(f64::from_bits(v.x)),
        TEXT => program().texts[v.x as usize].text.clone(),
        RANGE => range_repr(v.x as i64, v.y as i64),
        _ => unreachable!("an error is no value"),
    }
}

/// as_text: how `say` prints it; a whole float loses its `.0`.
fn as_text(v: Value) -> String {
    match v.tag {
        NONE => String::new(),
        FLOAT => tidy_text(f64::from_bits(v.x)),
        _ => shown(v),
    }
}

fn tidy_text(f: f64) -> String {
    if f.is_finite() && f.fract() == 0.0 {
        if f == 0.0 { "0".into() } else { format!("{:.0}", f) }
    } else {
        float_repr(f)
    }
}

/// as_code: how the words written for an argument show in an error.
fn as_code(v: Value) -> String {
    match v.tag {
        TEXT => program().texts[v.x as usize].code.clone(),
        FLOAT => tidy_text(f64::from_bits(v.x)),
        _ => shown(v),
    }
}

fn describe(v: Value) -> String {
    match v.tag {
        NONE => "nothing".into(),
        TEXT => program().texts[v.x as usize].repr.clone(),
        _ => shown(v),
    }
}

// ------------------------------------------------------------ errors

enum Fault {
    /// the word's own complaint (DefException): said as it is
    Said(String),
    /// a Python exception inside the word: said with the words that called it
    Raised(&'static str, String),
}

fn overflow() -> Fault {
    Fault::Raised("OverflowError", "the result does not fit in 64 bits".into())
}

/// # Safety
/// `parameters` points to as many values as the site's function has parameters.
unsafe fn site_text(site: u64, parameters: *const Value) -> String {
    program().sites[site as usize]
        .iter()
        .map(|segment| match segment {
            Segment::Text(text) => text.clone(),
            Segment::Parameter(n) => as_code(*parameters.add(*n)),
        })
        .collect()
}

fn set_failure(message: String) {
    *FAILURE.lock().unwrap() = message;
}

unsafe fn fail(fault: Fault, site: u64, parameters: *const Value) {
    set_failure(match fault {
        Fault::Said(message) => message,
        Fault::Raised(kind, message) => format!("in '{}': {kind}: {message}", site_text(site, parameters)),
    });
}

// ------------------------------------------------------------ numbers

const TWO_63: f64 = 9_223_372_036_854_775_808.0;

/// tidy: a whole float is a whole number.
fn tidy(f: f64) -> Result<Number, Fault> {
    if f.is_finite() && f.fract() == 0.0 {
        if (-TWO_63..TWO_63).contains(&f) {
            Ok(Number::Int(f as i64))
        } else {
            Err(overflow())
        }
    } else {
        Ok(Number::Float(f))
    }
}

/// number(value), as values.py has it.
fn number(v: Value) -> Result<Number, Fault> {
    let wrong = || Fault::Said(format!("expected a number, got {}", describe(v)));
    match v.tag {
        BOOL | INT => Ok(Number::Int(v.x as i64)),
        FLOAT => tidy(f64::from_bits(v.x)),
        TEXT => match program().texts[v.x as usize].number {
            Written::Number(n) => Ok(n),
            Written::TooBig => Err(overflow()),
            Written::No => Err(wrong()),
        },
        _ => Err(wrong()),
    }
}

fn real(n: Number) -> f64 {
    match n {
        Number::Int(i) => i as f64,
        Number::Float(f) => f,
    }
}

/// A whole number and a float compared exactly, as Python does.
fn compare_mixed(i: i64, f: f64) -> Option<Ordering> {
    if f.is_nan() {
        None
    } else if f >= TWO_63 {
        Some(Ordering::Less)
    } else if f < -TWO_63 {
        Some(Ordering::Greater)
    } else {
        let whole = f.trunc();
        Some(i.cmp(&(whole as i64)).then(0.0.partial_cmp(&(f - whole)).unwrap()))
    }
}

fn compare(a: Number, b: Number) -> Option<Ordering> {
    match (a, b) {
        (Number::Int(a), Number::Int(b)) => Some(a.cmp(&b)),
        (Number::Float(a), Number::Float(b)) => a.partial_cmp(&b),
        (Number::Int(a), Number::Float(b)) => compare_mixed(a, b),
        (Number::Float(a), Number::Int(b)) => compare_mixed(b, a).map(Ordering::reverse),
    }
}

/// Python's == for two values that are not both numbers.
fn same(a: Value, b: Value) -> bool {
    match (a.tag, b.tag) {
        (NONE, NONE) => true,
        (TEXT, TEXT) => program().texts[a.x as usize].text == program().texts[b.x as usize].text,
        (RANGE, RANGE) => a.x == b.x && a.y == b.y,
        _ => false,
    }
}

pub const ADD: u64 = 0;
pub const SUB: u64 = 1;
pub const MUL: u64 = 2;
pub const DIV: u64 = 3;
pub const LT: u64 = 4;
pub const GT: u64 = 5;
pub const LE: u64 = 6;
pub const GE: u64 = 7;
pub const EQ: u64 = 8;
pub const NUMBERS: u64 = 9;

fn operate(op: u64, a: Value, b: Value) -> Result<Value, Fault> {
    if op == EQ {
        return Ok(Value::boolean(match number(a).and_then(|a| Ok((a, number(b)?))) {
            Ok((a, b)) => compare(a, b) == Some(Ordering::Equal),
            Err(Fault::Said(_)) => same(a, b),
            Err(fault) => return Err(fault),
        }));
    }
    let (a, b) = (number(a)?, number(b)?);
    if (LT..=GE).contains(&op) {
        let order = compare(a, b);
        return Ok(Value::boolean(match op {
            LT => order == Some(Ordering::Less),
            GT => order == Some(Ordering::Greater),
            LE => matches!(order, Some(Ordering::Less | Ordering::Equal)),
            _ => matches!(order, Some(Ordering::Greater | Ordering::Equal)),
        }));
    }
    if op == NUMBERS {
        return match (a, b) {
            (Number::Int(a), Number::Int(b)) => Ok(Value { tag: RANGE, x: a as u64, y: b as u64 }),
            _ => Err(Fault::Raised("TypeError", "'float' object cannot be interpreted as an integer".into())),
        };
    }
    if op == DIV {
        if real(b) == 0.0 {
            return Err(Fault::Raised("ZeroDivisionError", "division by zero".into()));
        }
        // beyond 2^53 a float no longer holds every whole number, and Python's
        // division of two whole numbers would give another result than this one
        let large = |n: Number| matches!(n, Number::Int(i) if i.unsigned_abs() > 1 << 53);
        let whole = |n: Number| matches!(n, Number::Int(_));
        if whole(a) && whole(b) && (large(a) || large(b)) {
            return Err(Fault::Raised("OverflowError", "too large to divide exactly".into()));
        }
        return Ok(match tidy(real(a) / real(b))? {
            Number::Int(i) => Value::int(i),
            Number::Float(f) => Value::float(f),
        });
    }
    match (a, b) {
        (Number::Int(a), Number::Int(b)) => match op {
            ADD => a.checked_add(b),
            SUB => a.checked_sub(b),
            _ => a.checked_mul(b),
        }
        .map(Value::int)
        .ok_or_else(overflow),
        (a, b) => {
            let (a, b) = (real(a), real(b));
            Ok(Value::float(match op {
                ADD => a + b,
                SUB => a - b,
                _ => a * b,
            }))
        }
    }
}

// ------------------------------------------------------------ called by the compiled code

/// # Safety
/// `given` points to two values, `out` to one, and `parameters` fits `site`.
#[no_mangle]
pub unsafe extern "C" fn rt_operate(op: u64, site: u64, given: *const Value, parameters: *const Value, out: *mut Value) {
    *out = match operate(op, *given, *given.add(1)) {
        Ok(value) => value,
        Err(fault) => {
            fail(fault, site, parameters);
            Value::FAILED
        }
    };
}

/// `for each` was given something that is no range.
///
/// # Safety
/// `given` points to a value, and `parameters` fits `site`.
#[no_mangle]
pub unsafe extern "C" fn rt_not_iterable(site: u64, given: *const Value, parameters: *const Value) {
    let kind = match (*given).tag {
        NONE => "NoneType",
        BOOL => "bool",
        INT => "int",
        FLOAT => "float",
        _ => return set_failure("not compiled yet: for each over a text".into()),
    };
    fail(Fault::Raised("TypeError", format!("'{kind}' object is not iterable")), site, parameters);
}

/// # Safety
/// `parameters` fits `site`.
#[no_mangle]
pub unsafe extern "C" fn rt_too_deep(site: u64, parameters: *const Value) {
    set_failure(format!("'{}' never finishes (it keeps matching itself)", site_text(site, parameters)));
}

/// Python's truth of a value.
///
/// # Safety
/// `given` points to a value.
#[no_mangle]
pub unsafe extern "C" fn rt_truth(given: *const Value) -> u64 {
    let v = *given;
    (match v.tag {
        NONE => false,
        BOOL | INT => v.x != 0,
        FLOAT => f64::from_bits(v.x) != 0.0,
        TEXT => !program().texts[v.x as usize].text.is_empty(),
        _ => true, // a range has a number
    }) as u64
}

fn print(line: String) {
    if writeln!(std::io::stdout(), "{line}").is_err() {
        std::process::exit(1);
    }
}

/// # Safety
/// `given` points to a value.
#[no_mangle]
pub unsafe extern "C" fn rt_say(given: *const Value) {
    print(as_text(*given));
}

/// A line of the program had a value: show it.
///
/// # Safety
/// `given` points to a value.
#[no_mangle]
pub unsafe extern "C" fn rt_result(given: *const Value) {
    if (*given).tag != NONE {
        print(shown(*given));
    }
}

extern "C" {
    /// The program's lines, compiled: not 0 when one failed.
    fn dl_main() -> u64;
    /// Not 0 when some def can call itself, directly or through others.
    static dl_recursive: u8;
}

#[cfg(not(test))]
#[no_mangle]
pub extern "C" fn main() -> i32 {
    // calls that can go deep get room for the deepest the compiled code allows,
    // whatever a def keeps; other programs are spared the cost of a thread
    let status = if unsafe { dl_recursive } == 0 {
        Some(unsafe { dl_main() })
    } else {
        let program = std::thread::Builder::new().stack_size(1 << 28).spawn(|| unsafe { dl_main() });
        program.ok().and_then(|thread| thread.join().ok())
    };
    let failed = status.map(|status| status != 0).unwrap_or_else(|| {
        set_failure("the program could not start".into());
        true
    });
    let _ = std::io::stdout().flush();
    if failed {
        eprintln!("{}", FAILURE.lock().unwrap());
    }
    failed as i32
}
