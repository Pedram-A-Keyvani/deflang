//! The library words, each as its Python body has it. A word borrows what it is
//! given and gives a value that is the receiver's.

use std::cmp::Ordering;
use std::io::Write;

use crate::heap::*;
use crate::python::*;

// numbered as the compiler numbers them; the first ten are also its operations
pub const ADD: u64 = 0;
pub const SUB: u64 = 1;
pub const DIV: u64 = 3;
pub const LT: u64 = 4;
pub const GT: u64 = 5;
pub const LE: u64 = 6;
pub const GE: u64 = 7;
pub const EQ: u64 = 8;
pub const RANGE_OF: u64 = 9;
pub const NUMBERS: u64 = 10;
pub const KEEP: u64 = 11;
pub const COUNT: u64 = 12;
pub const FIRST: u64 = 13;
pub const LAST: u64 = 14;
pub const LARGEST: u64 = 15;
pub const SMALLEST: u64 = 16;
pub const SUM: u64 = 17;
pub const JOINED: u64 = 18;
pub const ITEM: u64 = 19;
pub const CONTAINS: u64 = 20;
pub const NEW_TABLE: u64 = 21;
pub const PUT: u64 = 22;
pub const AT: u64 = 23;
pub const HAS: u64 = 24;
pub const NAMES: u64 = 25;
pub const OVER: u64 = 26;
pub const WORDS: u64 = 27;
pub const UPPER: u64 = 28;
pub const LOWER: u64 = 29;
pub const STARTS: u64 = 30;
pub const SPLIT: u64 = 31;
pub const WITHOUT: u64 = 32;
pub const JOIN: u64 = 33;
pub const APPEND: u64 = 34;
pub const REMOVE: u64 = 35;
pub const LITERAL: u64 = 36;
pub const ASK: u64 = 37;
pub const ASK_MANY: u64 = 38;
pub const BOTH: u64 = 39;
pub const EITHER: u64 = 40;
pub const NOT: u64 = 41;
pub const ROUNDED: u64 = 42;
pub const ROUNDED_TO: u64 = 43;

fn new_text(s: impl Into<String>) -> Value {
    text(s.into())
}

/// What a loop over `v` goes through, each item the receiver's.
fn items(v: Value) -> Result<Vec<Value>, Fault> {
    Ok(match data(v) {
        Some(Data::List(items)) => items.iter().map(|item| retain(*item)).collect(),
        Some(Data::Text(s)) => s.chars().map(|c| new_text(c.to_string())).collect(),
        Some(Data::Table(table)) => table.keys.iter().map(|key| new_text(key.clone())).collect(),
        None => return Err(type_error(format!("'{}' object is not iterable", kind(v)))),
    })
}

/// Run `with`, which changes nothing, on the items of `v`.
fn each<T>(v: Value, with: impl FnOnce(&[Value]) -> Result<T, Fault>) -> Result<T, Fault> {
    if let Some(Data::List(items)) = data(v) {
        return with(items);
    }
    let all = items(v)?;
    let result = with(&all);
    all.into_iter().for_each(release);
    result
}

fn length(v: Value) -> Result<i64, Fault> {
    Ok(match data(v) {
        Some(Data::List(items)) => items.len(),
        Some(Data::Text(s)) => s.chars().count(),
        Some(Data::Table(table)) => table.keys.len(),
        None => return Err(type_error(format!("object of type '{}' has no len()", kind(v)))),
    } as i64)
}

/// v[index]
fn subscript(v: Value, index: Number) -> Result<Value, Fault> {
    let at = |length: usize, what: &str| -> Result<usize, Fault> {
        let Number::Int(n) = index else {
            return Err(type_error(if what == "list" {
                "list indices must be integers or slices, not float".into()
            } else {
                "string indices must be integers, not 'float'".to_string()
            }));
        };
        let n = if n < 0 { n.saturating_add(length as i64) } else { n };
        if (0..length as i64).contains(&n) {
            Ok(n as usize)
        } else {
            Err(Fault::Raised("IndexError", format!("{what} index out of range")))
        }
    };
    match data(v) {
        Some(Data::List(items)) => Ok(retain(items[at(items.len(), "list")?])),
        Some(Data::Text(s)) => {
            let n = at(s.chars().count(), "string")?;
            Ok(new_text(s.chars().nth(n).expect("in range").to_string()))
        }
        // a table's names are texts: no number is one
        Some(Data::Table(_)) => Err(Fault::Raised("KeyError", repr(index.value()))),
        None => Err(type_error(format!("'{}' object is not subscriptable", kind(v)))),
    }
}

/// `what in v`
fn contains(v: Value, what: Value) -> Result<bool, Fault> {
    match data(v) {
        Some(Data::List(items)) => Ok(items.iter().any(|item| equal(*item, what))),
        Some(Data::Text(s)) => match what.tag {
            TEXT => Ok(s.contains(str_of(what))),
            _ => Err(type_error(format!("'in <string>' requires string as left operand, not {}", kind(what)))),
        },
        Some(Data::Table(table)) => match what.tag {
            TEXT => Ok(table.get(str_of(what)).is_some()),
            LIST | TABLE => Err(type_error(format!("cannot use '{0}' as a dict key (unhashable type: '{0}')", kind(what)))),
            _ => Ok(false),
        },
        None => Err(type_error(format!("argument of type '{}' is not a container or iterable", kind(v)))),
    }
}

fn no_attribute(v: Value, name: &str) -> Fault {
    Fault::Raised("AttributeError", format!("'{}' object has no attribute '{name}'", kind(v)))
}

/// Python's sum of numbers: whole while they are, then floats added with what
/// rounding loses kept aside (Neumaier), as CPython does.
fn sum(numbers: &[Value]) -> Result<Value, Fault> {
    let mut whole: i64 = 0;
    let mut real_sum: Option<(f64, f64)> = None; // the total and what it lost
    for item in numbers {
        let n = number(*item)?;
        match (&mut real_sum, n) {
            (None, Number::Int(i)) => whole = whole.checked_add(i).ok_or_else(overflow)?,
            (None, Number::Float(f)) => real_sum = Some((whole as f64 + f, 0.0)),
            (Some((total, lost)), n) => {
                let x = real(n);
                let t = *total + x;
                *lost += if total.abs() >= x.abs() { (*total - t) + x } else { (x - t) + *total };
                *total = t;
            }
        }
    }
    Ok(match real_sum {
        None => Value::int(whole),
        Some((total, lost)) => Value::float(if lost != 0.0 && lost.is_finite() { total + lost } else { total }),
    })
}

fn extreme(v: Value, better: Ordering, name: &str) -> Result<Value, Fault> {
    each(v, |all| {
        let mut best: Option<Number> = None;
        for item in all {
            let n = number(*item)?;
            if best.is_none_or(|best| compare(n, best) == Some(better)) {
                best = Some(n);
            }
        }
        best.map(Number::value).ok_or_else(|| Fault::Raised("ValueError", format!("{name}() iterable argument is empty")))
    })
}

fn operate(op: u64, a: Value, b: Value) -> Result<Value, Fault> {
    if op == EQ {
        return Ok(Value::boolean(match number(a).and_then(|a| Ok((a, number(b)?))) {
            Ok((a, b)) => compare(a, b) == Some(Ordering::Equal),
            Err(Fault::Said(_)) => equal(a, b),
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
    if op == RANGE_OF || op == NUMBERS {
        let (Number::Int(first), Number::Int(last)) = (a, b) else {
            return Err(type_error("'float' object cannot be interpreted as an integer"));
        };
        if op == RANGE_OF {
            return Ok(Value { tag: RANGE, x: first as u64, y: last as u64 });
        }
        // how many, if Python can count them
        let count = first.abs_diff(last);
        let Some(count) = count.checked_add(1).filter(|count| *count <= i64::MAX as u64) else {
            return Err(Fault::Raised("OverflowError", "Python int too large to convert to C ssize_t".into()));
        };
        let mut items = Vec::new();
        if items.try_reserve_exact(count as usize).is_err() {
            return Err(Fault::Raised("MemoryError", String::new()));
        }
        let step: i64 = if last >= first { 1 } else { -1 };
        items.extend((0..count as i64).map(|n| Value::int(first + n * step)));
        return Ok(list(items));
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
        return Ok(tidy(real(a) / real(b))?.value());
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

/// round(x): the nearest whole number, the even one when two are as near.
fn rounded(x: Number) -> Result<Value, Fault> {
    Ok(match x {
        Number::Int(i) => Value::int(i),
        Number::Float(f) if f.is_nan() => return Err(Fault::Raised("ValueError", "cannot convert float NaN to integer".into())),
        Number::Float(f) if f.is_infinite() => {
            return Err(Fault::Raised("OverflowError", "cannot convert float infinity to integer".into()))
        }
        Number::Float(f) => tidy(f.round_ties_even())?.value(),
    })
}

/// The decimal digits after the point in the exact value of a float with a fraction:
/// as many as the binary digits it has after the point.
fn decimals(f: f64) -> i64 {
    let bits = f.to_bits();
    let (exponent, fraction) = ((bits >> 52 & 0x7ff) as i64, bits & ((1 << 52) - 1));
    let (whole, power) = if exponent == 0 { (fraction, -1074) } else { (fraction | 1 << 52, exponent - 1075) };
    -(power + i64::from(whole.trailing_zeros()))
}

/// A float with a fraction, written with `places` decimal places, from its exact
/// value; halfway between two, the one whose last digit is even.
fn with_places(f: f64, places: usize) -> String {
    if decimals(f) != places as i64 + 1 {
        return format!("{:.*}", places, f); // not halfway: Rust rounds to the nearer one
    }
    let mut digits = format!("{:.*}", places + 1, f).into_bytes(); // all of them
    digits.pop(); // the 5
    if digits.last() == Some(&b'.') {
        digits.pop();
    }
    if digits.last().is_some_and(|last| last % 2 == 1) {
        let mut at = digits.len();
        loop {
            if at == 0 || !(digits[at - 1].is_ascii_digit() || digits[at - 1] == b'.') {
                digits.insert(at, b'1'); // before the first digit
                break;
            }
            at -= 1;
            match digits[at] {
                b'.' => {}
                b'9' => digits[at] = b'0',
                _ => {
                    digits[at] += 1;
                    break;
                }
            }
        }
    }
    String::from_utf8(digits).expect("digits")
}

/// number(round(x, places)): to that many decimal places, or with fewer than none
/// to tens, hundreds and so on. A float is rounded as its exact binary value is.
fn rounded_to(x: Number, places: Number) -> Result<Value, Fault> {
    let Number::Int(places) = places else {
        return Err(type_error("'float' object cannot be interpreted as an integer"));
    };
    // the size of the step rounded to, when it is tens or more
    let step = (places < 0).then(|| 10i128.checked_pow(u32::try_from(places.unsigned_abs()).unwrap_or(u32::MAX)));
    Ok(match x {
        Number::Int(i) => match step {
            None => Value::int(i),
            Some(None) => Value::int(0),
            Some(Some(step)) => {
                let (mut steps, rest) = ((i as i128).div_euclid(step), (i as i128).rem_euclid(step));
                if rest > step - rest || (rest == step - rest && steps % 2 != 0) {
                    steps += 1;
                }
                Value::int(i64::try_from(steps * step).map_err(|_| overflow())?)
            }
        },
        // nothing to round, or more places than any float has
        Number::Float(f) if !f.is_finite() || places > 323 => Value::float(f),
        // a float that is left one by `number` has a fraction, so it is below 2^53
        Number::Float(f) => match step {
            None => tidy(with_places(f, places as usize).parse().expect("a float"))?.value(),
            Some(step) => {
                let whole = f.abs().trunc() as i128;
                let steps = match step {
                    // the fraction puts what is halfway over it
                    Some(step) => (whole / step + i128::from(whole % step >= step - step / 2)) * step,
                    None => 0,
                };
                Value::int(if f < 0.0 { -steps } else { steps } as i64)
            }
        },
    })
}

/// input(prompt).strip(), as the number it reads as, if it is one.
fn ask(prompt: &str) -> Result<Value, Fault> {
    let mut out = std::io::stdout();
    if out.write_all(prompt.as_bytes()).and_then(|_| out.flush()).is_err() {
        std::process::exit(1);
    }
    let mut line = String::new();
    match std::io::stdin().read_line(&mut line) {
        Ok(0) => Err(Fault::Raised("EOFError", "EOF when reading a line".into())),
        Ok(_) => {
            let line = line.trim_matches(space);
            written(line).map(|number| number.map(Number::value)).unwrap_or_else(|| Ok(new_text(line)))
        }
        Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
            Err(Fault::Raised("UnicodeDecodeError", "the input is not UTF-8".into()))
        }
        Err(error) => Err(Fault::Raised("OSError", error.to_string())),
    }
}

pub fn word(code: u64, given: &[Value]) -> Result<Value, Fault> {
    let a = *given.first().unwrap_or(&Value::NOTHING);
    let b = *given.get(1).unwrap_or(&Value::NOTHING);
    Ok(match code {
        ADD..=NUMBERS => operate(code, a, b)?,
        BOTH => Value::boolean(truth(a) && truth(b)),
        EITHER => Value::boolean(truth(a) || truth(b)),
        NOT => Value::boolean(!truth(a)),
        ROUNDED => rounded(number(a)?)?,
        ROUNDED_TO => {
            let x = number(a)?;
            rounded_to(x, number(b)?)?
        }
        KEEP => kept(a),
        COUNT => Value::int(length(a)?),
        FIRST => subscript(a, Number::Int(0))?,
        LAST => subscript(a, Number::Int(-1))?,
        LARGEST => extreme(a, Ordering::Greater, "max")?,
        SMALLEST => extreme(a, Ordering::Less, "min")?,
        SUM => each(a, sum)?,
        JOINED => {
            let between = shown(b);
            each(a, |all| Ok(new_text(all.iter().map(|item| as_text(*item)).collect::<Vec<_>>().join(&between))))?
        }
        ITEM => {
            let index = match number(b)? {
                Number::Int(n) => Number::Int(n.checked_sub(1).ok_or_else(overflow)?),
                Number::Float(f) => Number::Float(f - 1.0),
            };
            subscript(a, index)?
        }
        CONTAINS => Value::boolean(contains(a, b)?),
        NEW_TABLE => table(Table::new()),
        PUT => {
            // given: the value, the table, the name
            let value = kept(a);
            match data(b) {
                Some(Data::Table(table)) => table.put(&as_text(given[2]), value),
                other => {
                    release(value);
                    return Err(type_error(match other {
                        Some(Data::List(_)) => "list indices must be integers or slices, not str".to_string(),
                        _ => format!("'{}' object does not support item assignment", kind(b)),
                    }));
                }
            }
            Value::NOTHING
        }
        AT => match data(a) {
            Some(Data::Table(table)) => table.get(&as_text(b)).map(retain).unwrap_or(Value::NOTHING),
            _ => return Err(no_attribute(a, "get")),
        },
        HAS => {
            let name = new_text(as_text(b));
            let found = contains(a, name);
            release(name);
            Value::boolean(found?)
        }
        NAMES => list(items(a)?),
        OVER => {
            // {**b, **a}, kept
            let mut both = Table::new();
            for from in [b, a] {
                let Some(Data::Table(table)) = data(from) else {
                    return Err(type_error(format!("'{}' object is not a mapping", kind(from))));
                };
                for (key, value) in table.keys.iter().zip(&table.values) {
                    both.put(key, kept(*value));
                }
            }
            table(both)
        }
        WORDS => list(shown(a).split(space).filter(|part| !part.is_empty()).map(new_text).collect()),
        UPPER => new_text(shown(a).to_uppercase()),
        LOWER => new_text(shown(a).to_lowercase()),
        STARTS => Value::boolean(as_text(a).starts_with(&as_text(b))),
        SPLIT => {
            let (whole, by) = (as_text(a), as_text(b));
            if by.is_empty() {
                return Err(Fault::Raised("ValueError", "empty separator".into()));
            }
            list(whole.split(&by).map(|part| new_text(part.trim_matches(space))).collect())
        }
        WITHOUT => {
            let (whole, end) = (as_text(a), as_text(b));
            let mut left = whole.as_str();
            while !end.is_empty() {
                match left.strip_suffix(&end) {
                    Some(shorter) => left = shorter,
                    None => break,
                }
            }
            new_text(left)
        }
        JOIN => {
            let known = given.iter().filter(|value| value.tag == TEXT).map(|value| str_of(*value).len()).sum();
            let mut joined = String::with_capacity(known);
            for value in given {
                match value.tag {
                    TEXT => joined.push_str(str_of(*value)),
                    _ => joined.push_str(&as_text(*value)),
                }
            }
            new_text(joined)
        }
        APPEND => {
            // given: the list, what to add (already a copy of its own)
            match data(a) {
                Some(Data::List(items)) => items.push(retain(b)),
                _ => return Err(no_attribute(a, "append")),
            }
            Value::NOTHING
        }
        REMOVE => {
            // given: what to remove, the list, the list's name
            let (what, from) = (a, b);
            if !contains(from, what)? {
                return Err(Fault::Said(format!("{} is not in {}", as_text(what), str_of(given[2]))));
            }
            match data(from) {
                Some(Data::List(items)) => {
                    let at = items.iter().position(|item| equal(*item, what)).expect("it is in");
                    release(items.remove(at));
                }
                _ => return Err(no_attribute(from, "remove")),
            }
            Value::NOTHING
        }
        LITERAL => list(given.iter().map(|item| kept(*item)).collect()),
        ASK => ask(&format!("   {}? ", str_of(a)))?,
        ASK_MANY => {
            let mut items = Vec::new();
            for n in 1..=a.x as i64 {
                items.push(ask(&format!("   {} {n}? ", str_of(b)))?);
            }
            list(items)
        }
        _ => unreachable!("no such word"),
    })
}
