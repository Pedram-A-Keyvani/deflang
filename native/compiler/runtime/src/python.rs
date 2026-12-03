//! What Python says about values: how they print, read as numbers and compare.

use std::cmp::Ordering;
use std::sync::OnceLock;

use crate::heap::*;

/// What the build learned from the Python that made it.
pub struct Unicode {
    pub unprintable: Vec<(u32, u32)>, // ranges, both ends included, in order
    pub zeros: Vec<u32>,              // the zero of each run of ten decimal digits
}

pub static UNICODE: OnceLock<Unicode> = OnceLock::new();

fn unicode() -> &'static Unicode {
    UNICODE.get().expect("rt_init has not run")
}

fn printable(c: char) -> bool {
    let c = c as u32;
    let ranges = &unicode().unprintable;
    let at = ranges.partition_point(|(_, last)| *last < c);
    ranges.get(at).is_none_or(|(first, _)| c < *first)
}

/// str.isspace.
pub fn space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

fn digit(c: char) -> Option<char> {
    if c.is_ascii_digit() {
        return Some(c);
    }
    let c = c as u32;
    unicode().zeros.iter().find(|zero| (**zero..**zero + 10).contains(&c)).map(|zero| char::from(b'0' + (c - zero) as u8))
}

pub fn repr_text(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') { '"' } else { '\'' };
    let mut out = String::from(quote);
    for c in text.chars() {
        match c {
            '\\' => out += "\\\\",
            '\n' => out += "\\n",
            '\r' => out += "\\r",
            '\t' => out += "\\t",
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if c < ' ' || c == '\x7f' => out += &format!("\\x{:02x}", c as u32),
            c if c > '\x7f' && !printable(c) => {
                out += &match c as u32 {
                    n if n < 0x100 => format!("\\x{n:02x}"),
                    n if n < 0x10000 => format!("\\u{n:04x}"),
                    n => format!("\\U{n:08x}"),
                }
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// `{:e}` of a float, as Python picks the digits. Both give the shortest that read
/// back; when the float is exactly halfway between two of those, Rust takes the
/// upper one and Python the one whose last digit is even.
fn shortest(f: f64) -> String {
    let short = format!("{:e}", f);
    let (mantissa, exponent) = short.split_once('e').unwrap();
    let digits = mantissa.bytes().filter(u8::is_ascii_digit).count();
    // halfway needs digits no further apart than the floats are: 15 of them or more
    if digits < 15 || mantissa.bytes().last().is_some_and(|last| last % 2 == 0) {
        return short;
    }
    let longer = format!("{:.*e}", digits, f); // one digit more
    if !longer.split_once('e').unwrap().0.ends_with('5') {
        return short;
    }
    let all = format!("{:.800e}", f); // every digit the float has
    let (all, all_exponent) = all.split_once('e').unwrap();
    let end = all.len() - all.bytes().rev().take_while(|digit| *digit == b'0').count();
    if end != longer.split_once('e').unwrap().0.len() || all_exponent != exponent {
        return short; // not halfway
    }
    let lower = format!("{}e{exponent}", all[..end - 1].trim_end_matches('.'));
    let even = lower.split_once('e').unwrap().0.bytes().last().is_some_and(|last| last % 2 == 0);
    if even && lower.parse() == Ok(f) {
        lower
    } else {
        short
    }
}

/// A float as Python's repr writes it.
pub fn float_repr(f: f64) -> String {
    if f.is_nan() {
        return "nan".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "inf".into() } else { "-inf".into() };
    }
    let scientific = shortest(f);
    let (mantissa, exponent) = scientific.split_once('e').unwrap();
    let exponent: i32 = exponent.parse().unwrap();
    if !(-4..16).contains(&exponent) {
        let sign = if exponent < 0 { '-' } else { '+' };
        return format!("{mantissa}e{sign}{:02}", exponent.abs());
    }
    let (sign, mantissa) = mantissa.split_at(usize::from(mantissa.starts_with('-')));
    let digits = mantissa.replace('.', "");
    if exponent < 0 {
        return format!("{sign}0.{}{digits}", "0".repeat(-exponent as usize - 1));
    }
    let whole = exponent as usize + 1;
    if digits.len() > whole {
        format!("{sign}{}.{}", &digits[..whole], &digits[whole..])
    } else {
        format!("{sign}{digits}{}.0", "0".repeat(whole - digits.len()))
    }
}

pub fn repr(v: Value) -> String {
    match v.tag {
        NONE => "None".into(),
        BOOL => if v.x != 0 { "True".into() } else { "False".into() },
        INT => (v.x as i64).to_string(),
        FLOAT => float_repr(f64::from_bits(v.x)),
        _ => match data(v) {
            Some(Data::Text(text)) => repr_text(text),
            Some(Data::List(items)) => {
                let items: Vec<String> = items.iter().map(|item| repr(*item)).collect();
                format!("[{}]", items.join(", "))
            }
            Some(Data::Table(table)) => {
                let pairs: Vec<String> =
                    table.keys.iter().zip(&table.values).map(|(key, value)| format!("{}: {}", repr_text(key), repr(*value))).collect();
                format!("{{{}}}", pairs.join(", "))
            }
            None => unreachable!("no such value"),
        },
    }
}

/// Python's str(value): how a line's value is shown.
pub fn shown(v: Value) -> String {
    if v.tag == TEXT {
        str_of(v).to_string()
    } else {
        repr(v)
    }
}

fn tidy_text(f: f64) -> String {
    if f.is_finite() && f.fract() == 0.0 {
        if f == 0.0 { "0".into() } else { format!("{:.0}", f) }
    } else {
        float_repr(f)
    }
}

/// as_text: how `say` prints a value; a whole float loses its `.0`.
pub fn as_text(v: Value) -> String {
    match v.tag {
        NONE => String::new(),
        FLOAT => tidy_text(f64::from_bits(v.x)),
        _ => shown(v),
    }
}

/// as_code: how the words written for an argument show in an error.
pub fn as_code(v: Value) -> String {
    match v.tag {
        TEXT if !str_of(v).contains('"') => format!("\"{}\"", str_of(v)),
        FLOAT => tidy_text(f64::from_bits(v.x)),
        _ => repr(v),
    }
}

pub fn describe(v: Value) -> String {
    if v.tag == NONE {
        "nothing".into()
    } else {
        repr(v)
    }
}

pub fn kind(v: Value) -> &'static str {
    match v.tag {
        NONE => "NoneType",
        BOOL => "bool",
        INT => "int",
        FLOAT => "float",
        TEXT => "str",
        LIST => "list",
        TABLE => "dict",
        _ => "range",
    }
}

// ------------------------------------------------------------ errors

pub enum Fault {
    /// the word's own complaint (DefException): said as it is
    Said(String),
    /// a Python exception inside the word: said with the words that called it
    Raised(&'static str, String),
}

pub fn overflow() -> Fault {
    Fault::Raised("OverflowError", "the result does not fit in 64 bits".into())
}

pub fn type_error(message: impl Into<String>) -> Fault {
    Fault::Raised("TypeError", message.into())
}

// ------------------------------------------------------------ numbers

#[derive(Clone, Copy)]
pub enum Number {
    Int(i64),
    Float(f64),
}

impl Number {
    pub fn value(self) -> Value {
        match self {
            Number::Int(i) => Value::int(i),
            Number::Float(f) => Value::float(f),
        }
    }
}

const TWO_63: f64 = 9_223_372_036_854_775_808.0;

/// tidy: a whole float is a whole number.
pub fn tidy(f: f64) -> Result<Number, Fault> {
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

/// parse_number: the number written in `text`, if it is one:
/// `[+-]?(\d+(\.\d*)?|\.\d+)([eE][+-]?\d+)?`, spaces around it aside.
pub fn written(text: &str) -> Option<Result<Number, Fault>> {
    let mut chars = text.trim_matches(space).chars().peekable();
    let mut plain = String::new();
    fn digits(chars: &mut std::iter::Peekable<std::str::Chars>, plain: &mut String) -> usize {
        let mut count = 0;
        while let Some(d) = chars.peek().and_then(|c| digit(*c)) {
            plain.push(d);
            chars.next();
            count += 1;
        }
        count
    }
    if let Some(sign) = chars.next_if(|c| matches!(c, '+' | '-')) {
        plain.push(sign);
    }
    let whole = digits(&mut chars, &mut plain);
    let mut real = false;
    if chars.next_if_eq(&'.').is_some() {
        real = true;
        plain.push('.');
        if digits(&mut chars, &mut plain) == 0 && whole == 0 {
            return None;
        }
    } else if whole == 0 {
        return None;
    }
    if chars.next_if(|c| matches!(c, 'e' | 'E')).is_some() {
        real = true;
        plain.push('e');
        if let Some(sign) = chars.next_if(|c| matches!(c, '+' | '-')) {
            plain.push(sign);
        }
        if digits(&mut chars, &mut plain) == 0 {
            return None;
        }
    }
    if chars.next().is_some() {
        return None;
    }
    Some(if real {
        tidy(plain.parse().expect("a float"))
    } else {
        plain.parse().map(Number::Int).map_err(|_| overflow())
    })
}

/// number(value), as values.py has it.
pub fn number(v: Value) -> Result<Number, Fault> {
    let wrong = || Fault::Said(format!("expected a number, got {}", describe(v)));
    match v.tag {
        BOOL | INT => Ok(Number::Int(v.x as i64)),
        FLOAT => tidy(f64::from_bits(v.x)),
        TEXT => written(str_of(v)).unwrap_or_else(|| Err(wrong())),
        _ => Err(wrong()),
    }
}

pub fn real(n: Number) -> f64 {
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

pub fn compare(a: Number, b: Number) -> Option<Ordering> {
    match (a, b) {
        (Number::Int(a), Number::Int(b)) => Some(a.cmp(&b)),
        (Number::Float(a), Number::Float(b)) => a.partial_cmp(&b),
        (Number::Int(a), Number::Float(b)) => compare_mixed(a, b),
        (Number::Float(a), Number::Int(b)) => compare_mixed(b, a).map(Ordering::reverse),
    }
}

/// Python's ==.
pub fn equal(a: Value, b: Value) -> bool {
    let plain = |v: Value| match v.tag {
        BOOL | INT => Some(Number::Int(v.x as i64)),
        FLOAT => Some(Number::Float(f64::from_bits(v.x))),
        _ => None,
    };
    if let (Some(a), Some(b)) = (plain(a), plain(b)) {
        return compare(a, b) == Some(Ordering::Equal);
    }
    match (a.tag, b.tag) {
        (NONE, NONE) => true,
        (TEXT, TEXT) | (LIST, LIST) | (TABLE, TABLE) => match (data(a), data(b)) {
            _ if a.x == b.x => true,
            (Some(Data::Text(a)), Some(Data::Text(b))) => a == b,
            (Some(Data::List(a)), Some(Data::List(b))) => a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| equal(*a, *b)),
            (Some(Data::Table(a)), Some(Data::Table(b))) => {
                a.keys.len() == b.keys.len() && a.keys.iter().zip(&a.values).all(|(key, value)| b.get(key).is_some_and(|other| equal(*value, other)))
            }
            _ => false,
        },
        _ => false,
    }
}

/// Python's truth of a value.
pub fn truth(v: Value) -> bool {
    match v.tag {
        NONE => false,
        BOOL | INT => v.x != 0,
        FLOAT => f64::from_bits(v.x) != 0.0,
        RANGE => true, // a range has a number
        _ => match data(v) {
            Some(Data::Text(text)) => !text.is_empty(),
            Some(Data::List(items)) => !items.is_empty(),
            Some(Data::Table(table)) => !table.keys.is_empty(),
            None => false,
        },
    }
}
