//! Values, and the texts, lists and tables some of them refer to.
//!
//! An object counts the references to it and is freed with the last one. Words that
//! keep a list or table keep a copy, so no object can come to hold itself, and
//! counting frees everything. A program runs on one thread: counts are plain.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

pub const NONE: u64 = 0;
pub const BOOL: u64 = 1;
pub const INT: u64 = 2;
pub const FLOAT: u64 = 3;
pub const TEXT: u64 = 4; // x: its object
pub const RANGE: u64 = 5; // x, y: the first and last number; only `for each` sees one
pub const LIST: u64 = 6; // x: its object
pub const TABLE: u64 = 7; // x: its object
pub const ERROR: u64 = 8; // no value: the error's message has been set

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Value {
    pub tag: u64,
    pub x: u64,
    pub y: u64,
}

impl Value {
    pub const NOTHING: Value = Value { tag: NONE, x: 0, y: 0 };
    pub const FAILED: Value = Value { tag: ERROR, x: 0, y: 0 };
    pub fn int(n: i64) -> Value {
        Value { tag: INT, x: n as u64, y: 0 }
    }
    pub fn float(f: f64) -> Value {
        Value { tag: FLOAT, x: f.to_bits(), y: 0 }
    }
    pub fn boolean(b: bool) -> Value {
        Value { tag: BOOL, x: b as u64, y: 0 }
    }
}

pub struct Table {
    pub keys: Vec<String>, // in the order they were put in
    pub values: Vec<Value>,
    index: HashMap<String, usize>,
}

impl Table {
    pub fn new() -> Table {
        Table { keys: Vec::new(), values: Vec::new(), index: HashMap::new() }
    }
    pub fn get(&self, key: &str) -> Option<Value> {
        self.index.get(key).map(|n| self.values[*n])
    }
    /// Put `value`, whose reference passes to the table, under `key`.
    pub fn put(&mut self, key: &str, value: Value) {
        match self.index.get(key) {
            Some(n) => release(std::mem::replace(&mut self.values[*n], value)),
            None => {
                self.index.insert(key.to_string(), self.keys.len());
                self.keys.push(key.to_string());
                self.values.push(value);
            }
        }
    }
}

pub enum Data {
    Text(String),
    List(Vec<Value>),
    Table(Table),
}

pub struct Object {
    count: u64,
    pub data: Data,
}

/// The count of a text written in the program: it is never freed.
const FOREVER: u64 = u64::MAX;

/// Objects made and not yet freed, not counting the program's own texts.
pub static LIVE: AtomicU64 = AtomicU64::new(0);

fn object(v: Value) -> Option<*mut Object> {
    (matches!(v.tag, TEXT | LIST | TABLE) && v.x != 0).then_some(v.x as *mut Object)
}

fn make(tag: u64, data: Data, count: u64) -> Value {
    if count != FOREVER {
        LIVE.fetch_add(1, Ordering::Relaxed);
    }
    Value { tag, x: Box::into_raw(Box::new(Object { count, data })) as u64, y: 0 }
}

pub fn text(text: String) -> Value {
    make(TEXT, Data::Text(text), 1)
}

pub fn program_text(text: String) -> Value {
    make(TEXT, Data::Text(text), FOREVER)
}

/// A list of `items`, whose references pass to it.
pub fn list(items: Vec<Value>) -> Value {
    make(LIST, Data::List(items), 1)
}

pub fn table(table: Table) -> Value {
    make(TABLE, Data::Table(table), 1)
}

/// What a value refers to. The reference must not be held across a change of the
/// same object.
pub fn data<'a>(v: Value) -> Option<&'a mut Data> {
    object(v).map(|o| unsafe { &mut (*o).data })
}

pub fn str_of<'a>(v: Value) -> &'a str {
    match data(v) {
        Some(Data::Text(text)) => text,
        _ => unreachable!("not a text"),
    }
}

/// One more reference to `v`; gives it back.
pub fn retain(v: Value) -> Value {
    if let Some(o) = object(v) {
        unsafe {
            if (*o).count != FOREVER {
                (*o).count += 1;
            }
        }
    }
    v
}

/// One reference to `v` less.
pub fn release(v: Value) {
    let Some(o) = object(v) else { return };
    unsafe {
        if (*o).count == FOREVER {
            return;
        }
        (*o).count -= 1;
        if (*o).count > 0 {
            return;
        }
        match Box::from_raw(o).data {
            Data::Text(_) => {}
            Data::List(items) => items.into_iter().for_each(release),
            Data::Table(table) => table.values.into_iter().for_each(release),
        }
    }
    LIVE.fetch_sub(1, Ordering::Relaxed);
}

/// What keeping `v` keeps: a list or table of its own, copied through. The copy
/// is the receiver's; anything else is one more reference.
pub fn kept(v: Value) -> Value {
    match data(v) {
        Some(Data::List(items)) => list(items.iter().map(|item| kept(*item)).collect()),
        Some(Data::Table(from)) => {
            let mut to = Table::new();
            for (key, value) in from.keys.iter().zip(&from.values) {
                to.put(key, kept(*value));
            }
            table(to)
        }
        _ => retain(v),
    }
}
