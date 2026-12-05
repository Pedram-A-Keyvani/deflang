//! The runtime of a compiled def-lang program.
//!
//! The compiled code does whole-number arithmetic and comparisons itself and calls
//! here for everything else. What a word gives, how a value prints and what an
//! error says follow the Python kernel and the library's Python bodies.
//!
//! An error ends the program, so nothing is released on the way out of one.

mod heap;
mod python;
mod words;

use std::io::Write;
use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock};

use heap::*;
use python::*;

enum Segment {
    Text(String),
    Parameter(usize),
}

static SITES: OnceLock<Vec<Vec<Segment>>> = OnceLock::new();
static FAILURE: Mutex<String> = Mutex::new(String::new());

fn unhex(word: &str) -> String {
    let digits = &word.as_bytes()[1..];
    let bytes = digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect();
    String::from_utf8(bytes).unwrap()
}

/// # Safety
/// `tables` points to `length` bytes, what the compiler embedded; `texts` to a word
/// for each of the program's texts.
#[no_mangle]
pub unsafe extern "C" fn rt_init(tables: *const u8, length: u64, texts: *mut u64) {
    let tables = std::str::from_utf8(std::slice::from_raw_parts(tables, length as usize)).unwrap();
    let mut words = tables.split_ascii_whitespace();
    let mut next = move || words.next().expect("the tables end early");
    assert_eq!(next(), "unprintable");
    let count: usize = next().parse().unwrap();
    let unprintable = (0..count).map(|_| (next().parse().unwrap(), next().parse().unwrap())).collect();
    assert_eq!(next(), "digits");
    let count: usize = next().parse().unwrap();
    let zeros = (0..count).map(|_| next().parse().unwrap()).collect();
    let _ = UNICODE.set(Unicode { unprintable, zeros });
    assert_eq!(next(), "texts");
    let count: usize = next().parse().unwrap();
    for n in 0..count {
        *texts.add(n) = program_text(unhex(next())).x;
    }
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
    let _ = SITES.set(sites);
}

// ------------------------------------------------------------ errors

/// # Safety
/// `parameters` points to as many values as the site's function has parameters.
unsafe fn site_text(site: u64, parameters: *const Value) -> String {
    SITES.get().expect("rt_init has not run")[site as usize]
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

// ------------------------------------------------------------ called by the compiled code

/// A library word, or an operation the compiled code did not do itself.
///
/// # Safety
/// `given` points to `count` values, `out` to one, and `parameters` fits `site`.
#[no_mangle]
pub unsafe extern "C" fn rt_word(code: u64, site: u64, given: *const Value, count: u64, parameters: *const Value, out: *mut Value) {
    let given = std::slice::from_raw_parts(given, count as usize);
    *out = match words::word(code, given) {
        Ok(value) => value,
        Err(fault) => {
            fail(fault, site, parameters);
            Value::FAILED
        }
    };
}

#[no_mangle]
pub extern "C" fn rt_retain(tag: u64, x: u64) {
    retain(Value { tag, x, y: 0 });
}

/// What keeping a value keeps (heap::kept): its x; the tag stays.
#[no_mangle]
pub extern "C" fn rt_keep(tag: u64, x: u64) -> u64 {
    kept(Value { tag, x, y: 0 }).x
}

#[no_mangle]
pub extern "C" fn rt_release(tag: u64, x: u64) {
    release(Value { tag, x, y: 0 });
}

/// The next item of what a `for each` goes through. `cursor` is where it is (an
/// item's number, or a byte of a text) and `size` how many names a table had.
/// Gives 1 with the item in `out`, 0 at the end, 2 after an error.
///
/// # Safety
/// `items`, `out` point to values, `cursor` and `size` to words; `parameters` fits `site`.
#[no_mangle]
pub unsafe extern "C" fn rt_next(items: *const Value, cursor: *mut u64, size: *mut u64, site: u64, parameters: *const Value, out: *mut Value) -> u64 {
    let items = *items;
    let at = *cursor as usize;
    let found = match data(items) {
        Some(Data::List(list)) => list.get(at).map(|item| (retain(*item), at + 1)),
        Some(Data::Text(s)) => s[at..].chars().next().map(|c| (text(c.to_string()), at + c.len_utf8())),
        Some(Data::Table(table)) => {
            if at == 0 {
                *size = table.keys.len() as u64;
            } else if table.keys.len() as u64 != *size {
                fail(Fault::Raised("RuntimeError", "dictionary changed size during iteration".into()), site, parameters);
                return 2;
            }
            table.keys.get(at).map(|key| (text(key.clone()), at + 1))
        }
        None => {
            fail(type_error(format!("'{}' object is not iterable", kind(items))), site, parameters);
            return 2;
        }
    };
    match found {
        Some((item, next)) => {
            *out = item;
            *cursor = next as u64;
            1
        }
        None => 0,
    }
}

/// A loop's name was set: the item of the list it named is replaced, if it is still
/// where it was. `held` is what the name stood for; it becomes the new value.
///
/// # Safety
/// `items`, `held` and `new` point to values.
#[no_mangle]
pub unsafe extern "C" fn rt_replace(items: *const Value, after: u64, held: *mut Value, new: *const Value) {
    if let Some(Data::List(list)) = data(*items) {
        if let Some(item) = list.get_mut(after as usize - 1) {
            if *item == *held {
                release(std::mem::replace(item, retain(*new)));
            }
        }
    }
    release(std::mem::replace(&mut *held, retain(*new)));
}

/// # Safety
/// `parameters` fits `site`.
#[no_mangle]
pub unsafe extern "C" fn rt_too_deep(site: u64, parameters: *const Value) {
    set_failure(format!("'{}' never finishes (it keeps matching itself)", site_text(site, parameters)));
}

/// The program stops at a line the interpreter cannot read, with the message of `site`.
///
/// # Safety
/// `parameters` fits `site`.
#[no_mangle]
pub unsafe extern "C" fn rt_stop(site: u64, parameters: *const Value) {
    set_failure(site_text(site, parameters));
}

/// `is not ?` found no answer to turn around.
#[no_mangle]
pub extern "C" fn rt_unanswered() {
    set_failure("\"answer\" is not defined: no line before this one left one".into());
}

/// The program stops with the message that is the text `x`.
#[no_mangle]
pub extern "C" fn rt_fail(x: u64) {
    set_failure(as_text(Value { tag: TEXT, x, y: 0 }));
}

/// # Safety
/// `given` points to a value.
#[no_mangle]
pub unsafe extern "C" fn rt_truth(given: *const Value) -> u64 {
    truth(*given) as u64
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
    } else if std::env::var_os("DEFLANG_COUNT_OBJECTS").is_some() {
        // for tests: what is left of what the program made
        eprintln!("objects left: {}", LIVE.load(Ordering::Relaxed));
    }
    failed as i32
}
