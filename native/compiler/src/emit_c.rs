//! A trial translator to C: the same program form and type analysis as the machine
//! code writer (code.rs), writing C for gcc instead. It covers only part of what
//! code.rs does; the rest fails the build and says so.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

use crate::input::{Expression, Function, Line, Make, Program};
use crate::library::{Type, Version};
use crate::types::{self as kind, combinations, Instance, Kinds, Types, PROGRAM};

// the words that are still the compiler's, numbered as the Rust runtime numbers them
const LITERAL: u64 = 36;
const ASK: u64 = 37;

const DEEPEST: u64 = 10_000;

fn later<T>(what: &str) -> Result<T, String> {
    Err(format!("not translated to C yet: {what}"))
}

/// The C type that holds a value of these kinds.
fn c_type(kinds: Kinds) -> &'static str {
    match kinds {
        0 | kind::NONE => "int",
        kind::BOOL | kind::INT => "long",
        kind::FLOAT => "double",
        kind::TEXT => "dl_text",
        kind::LIST => "dl_list",
        kind::TABLE => "dl_table",
        _ => "dl_value",
    }
}

fn general(kinds: Kinds) -> bool {
    c_type(kinds) == "dl_value"
}

/// `value`, of kinds `kinds`, as a general value (the same reference).
fn boxed(value: &str, kinds: Kinds) -> String {
    match kinds {
        // nothing is held, but what gives it still has to run
        0 | kind::NONE => format!("((void)({value}), dl_nothing())"),
        kind::BOOL => format!("dl_bool({value})"),
        kind::INT => format!("dl_int({value})"),
        kind::FLOAT => format!("dl_float({value})"),
        kind::TEXT => format!("dl_of_text({value})"),
        kind::LIST => format!("dl_of_list({value})"),
        kind::TABLE => format!("dl_of_table({value})"),
        _ => value.into(),
    }
}

/// `value` of kinds `from` where kinds `to` are held.
fn convert(value: &str, from: Kinds, to: Kinds) -> String {
    if from == to || (from != 0 && c_type(from) == c_type(to) && !(general(from) || general(to))) {
        return value.into();
    }
    if general(to) {
        return boxed(value, from);
    }
    if c_type(to) == "int" {
        return format!("((void)({value}), 0)");
    }
    if from == 0 {
        return format!("({}){{0}}", c_type(to)); // never reached
    }
    let field = match to {
        kind::BOOL | kind::INT => "i",
        kind::FLOAT => "f",
        kind::TEXT => "text",
        kind::LIST => "list",
        kind::TABLE => "table",
        _ => return "0".into(),
    };
    if general(from) {
        format!("{value}.as.{field}")
    } else {
        value.into()
    }
}

fn keep(value: &str, kinds: Kinds) -> Option<String> {
    Some(match c_type(kinds) {
        "dl_text" => format!("dl_text_keep({value});"),
        "dl_list" => format!("dl_list_keep({value});"),
        "dl_table" => format!("dl_table_keep({value});"),
        "dl_value" if kinds & kind::HEAP != 0 => format!("dl_keep({value});"),
        _ => return None,
    })
}

fn drop_(value: &str, kinds: Kinds) -> Option<String> {
    Some(match c_type(kinds) {
        "dl_text" => format!("dl_text_drop({value});"),
        "dl_list" => format!("dl_list_drop({value});"),
        "dl_table" => format!("dl_table_drop({value});"),
        "dl_value" if kinds & kind::HEAP != 0 => format!("dl_drop({value});"),
        _ => return None,
    })
}

/// An expression worked out: the C name or constant that has it, and its kinds. The
/// reference is the receiver's.
#[derive(Clone)]
struct Held(String, Kinds);

fn nothing() -> Held {
    Held("0".into(), kind::NONE)
}

struct Writer<'a> {
    program: &'a Program<'a>,
    types: &'a Types,
    out: String,
    temporaries: usize,
    variables: Vec<Kinds>,
    parameters: Vec<Kinds>, // as the call gave them: errors show these
    loops: Vec<usize>,      // the names of the loops over lists around the code being written
    instance: usize,        // the def being written
    places: BTreeMap<(usize, u64), String>, // the functions that say where an error happened
    used: BTreeSet<(usize, usize)>,         // the versions of library words that are called
}

impl Writer<'_> {
    fn line(&mut self, text: String) {
        self.out.push_str("    ");
        self.out.push_str(&text);
        self.out.push('\n');
    }

    fn temporary(&mut self, kinds: Kinds, value: String) -> Held {
        self.temporaries += 1;
        let name = format!("t{}", self.temporaries);
        self.line(format!("{} {name} = {value};", c_type(kinds)));
        Held(name, kinds)
    }

    fn release(&mut self, held: &Held) {
        if let Some(statement) = drop_(&held.0, held.1) {
            self.line(statement);
        }
    }

    /// Where an error at `site` happened. In a def it is put together by a function of
    /// its own: made in place, it would take room in the def even when nothing fails.
    fn place(&mut self, site: u64) -> String {
        if self.parameters.is_empty() {
            return format!("((dl_where){{&site{site}, 0}})");
        }
        let name = format!("at{}_{site}", self.instance);
        let taken: Vec<String> = self.parameters.iter().enumerate().map(|(n, kinds)| format!("{} p{n}", c_type(*kinds))).collect();
        let shown: Vec<String> = self.parameters.iter().enumerate().map(|(n, kinds)| format!("    shown[{n}] = {};\n", boxed(&format!("p{n}"), *kinds))).collect();
        let count = shown.len();
        self.places.entry((self.instance, site)).or_insert_with(|| {
            format!(
                "static __attribute__((noinline)) dl_where {name}({}) {{\n    static _Thread_local dl_value shown[{count}];\n{}    return (dl_where){{&site{site}, shown}};\n}}\n",
                taken.join(", "),
                shown.concat()
            )
        });
        let given: Vec<String> = (0..count).map(|n| format!("p{n}")).collect();
        format!("{name}({})", given.join(", "))
    }

    fn truth(&mut self, held: &Held) -> String {
        match held.1 {
            kind::BOOL | kind::INT => held.0.clone(),
            0 | kind::NONE => "0".into(),
            kind::FLOAT => format!("({} != 0.0)", held.0),
            kind::TEXT => format!("({}.length != 0)", held.0),
            _ => {
                let truth = self.temporary(kind::BOOL, format!("dl_truth({})", boxed(&held.0, held.1)));
                self.release(held);
                truth.0
            }
        }
    }

    fn variable(&self, number: usize) -> Result<Kinds, String> {
        self.variables.get(number).copied().ok_or_else(|| "no such variable".into())
    }

    fn assign(&mut self, number: usize, value: Held) -> Result<(), String> {
        if self.loops.contains(&number) {
            return later("setting the name of a loop over a list");
        }
        let kinds = self.variable(number)?;
        if let Some(statement) = drop_(&format!("v{number}"), kinds) {
            self.line(statement);
        }
        self.line(format!("v{number} = {};", convert(&value.0, value.1, kinds)));
        Ok(())
    }

    fn expression(&mut self, expression: &Expression) -> Result<Held, String> {
        Ok(match expression {
            Expression::None => nothing(),
            Expression::Bool(b) => Held((*b as i64).to_string(), kind::BOOL),
            Expression::Int(n) => Held(if *n == i64::MIN { "(-9223372036854775807L - 1)".into() } else { format!("{n}L") }, kind::INT),
            Expression::Float(bits) => self.temporary(kind::FLOAT, format!("((union {{ long i; double f; }}){{.i = {bits}L}}).f")),
            Expression::Text(index) => self.temporary(kind::TEXT, format!("dl_text_keep(literal[{index}])")),
            Expression::Variable(number) => {
                let kinds = self.variable(*number)?;
                let held = self.temporary(kinds, format!("v{number}"));
                if let Some(statement) = keep(&held.0, kinds) {
                    self.line(statement);
                }
                held
            }
            Expression::Set(number, value) => {
                let value = self.expression(value)?;
                let value = self.kept(value);
                self.assign(*number, value)?;
                nothing()
            }
            Expression::Say(value) => {
                let value = self.expression(value)?;
                match value.1 {
                    kind::INT => self.line(format!("printf(\"%ld\\n\", {});", value.0)),
                    _ => self.line(format!("dl_say({});", boxed(&value.0, value.1))),
                }
                self.release(&value);
                nothing()
            }
            Expression::Ask(number, site, name) => {
                let place = self.place(*site);
                let value = self.temporary(kind::ASKED, format!("dl_ask(literal[{name}].at, literal[{name}].length, {place})"));
                self.assign(*number, value)?;
                nothing()
            }
            Expression::Operate(operation, site, a, b) => {
                let a = self.expression(a)?;
                let b = self.expression(b)?;
                self.operate(*operation, *site, a, b, self.kinds_of(expression))?
            }
            Expression::If(condition, then, otherwise) => {
                let condition = self.expression(condition)?;
                let truth = self.truth(&condition);
                let kinds = self.kinds_of(then) | self.kinds_of(otherwise);
                self.temporaries += 1;
                let result = format!("t{}", self.temporaries);
                self.line(format!("{} {result};", c_type(kinds)));
                self.line(format!("if ({truth}) {{"));
                let value = self.expression(then)?;
                self.line(format!("{result} = {};", convert(&value.0, value.1, kinds)));
                self.line("} else {".into());
                let value = self.expression(otherwise)?;
                self.line(format!("{result} = {};", convert(&value.0, value.1, kinds)));
                self.line("}".into());
                Held(result, kinds)
            }
            Expression::Append(number, make, site, value) => {
                let value = self.expression(value)?;
                let value = self.kept(value);
                match make {
                    Make::Never => {}
                    Make::Always => {
                        let list = self.temporary(kind::LIST, "dl_list_new()".into());
                        self.assign(*number, list)?;
                    }
                    Make::IfUnset => return later("a list that only some lines make"),
                }
                let kinds = self.variable(*number)?;
                let list = format!("v{number}");
                match (kinds, value.1) {
                    (kind::LIST, kind::INT) => self.line(format!("dl_list_add_int({list}, {});", value.0)),
                    (kind::LIST, kind::TEXT) => {
                        self.line(format!("dl_list_add_text({list}, {});", value.0));
                        self.release(&value);
                    }
                    (kind::LIST, _) => self.line(format!("dl_list_add({list}, {});", boxed(&value.0, value.1))),
                    _ => {
                        let place = self.place(*site);
                        self.line(format!("dl_append({}, {}, {place});", boxed(&list, kinds), boxed(&value.0, value.1)));
                    }
                }
                nothing()
            }
            Expression::Word(code, _, arguments) => self.word(*code, arguments)?,
            Expression::Library(number, site, arguments) => self.library(*number, *site, arguments, self.kinds_of(expression))?,
            Expression::Each(site, number, source, step) => {
                let items = self.expression(source)?;
                if items.1 == kind::RANGE {
                    self.count(*number, &items, step)?;
                } else {
                    let held = self.held(source);
                    self.each(*site, *number, items, held, step)?;
                }
                nothing()
            }
            Expression::Call(function, site, arguments) => self.call(*function, *site, arguments)?,
            _ => return later("this kind of line (a question, `is not ?`, a variable only some lines set, `give` of several)"),
        })
    }

    fn kept(&mut self, value: Held) -> Held {
        match value.1 {
            kinds if kinds & (kind::LIST | kind::TABLE) == 0 => value,
            kinds => {
                let copy = self.temporary(kinds, convert(&format!("dl_kept({})", boxed(&value.0, kinds)), kind::ANY, kinds));
                copy
            }
        }
    }

    fn operate(&mut self, operation: u64, site: u64, a: Held, b: Held, kinds: Kinds) -> Result<Held, String> {
        if operation == 9 {
            // `numbers from`, only where a `for each` goes through it: two whole numbers
            let first = self.whole(&a, site, operation, &a, &b);
            let last = self.whole(&b, site, operation, &a, &b);
            self.release(&a);
            self.release(&b);
            return Ok(Held(format!("{first}:{last}"), kind::RANGE));
        }
        if operation == 3 {
            return later("`/`");
        }
        let compare = [(4, "<"), (5, ">"), (6, "<="), (7, ">="), (8, "==")].iter().find(|(n, _)| *n == operation).map(|(_, sign)| *sign);
        if a.1 == kind::INT && b.1 == kind::INT {
            if let Some(sign) = compare {
                return Ok(self.temporary(kind::BOOL, format!("{} {sign} {}", a.0, b.0)));
            }
            let name = ["DL_ADD", "DL_SUB", "DL_MUL"][operation as usize];
            let place = self.place(site);
            return Ok(self.temporary(kind::INT, format!("{name}({}, {}, {place})", a.0, b.0)));
        }
        let place = self.place(site);
        let call = format!("dl_operate({operation}, {}, {}, {place})", boxed(&a.0, a.1), boxed(&b.0, b.1));
        if a.1 & b.1 & kind::INT == 0 {
            let result = self.temporary(kinds, convert(&call, kind::ANY, kinds));
            self.release(&a);
            self.release(&b);
            return Ok(result);
        }
        let tests: Vec<String> = [&a, &b].iter().filter(|value| general(value.1)).map(|value| format!("{}.tag == DL_INT", value.0)).collect();
        let tests = if tests.is_empty() { "0".into() } else { tests.join(" && ") }; // not both can be anything else
        let (x, y) = (convert(&a.0, a.1, kind::INT), convert(&b.0, b.1, kind::INT));
        let (whole, gives) = match compare {
            Some(sign) => (format!("{x} {sign} {y}"), kind::BOOL),
            None => (format!("{}({x}, {y}, {place})", ["DL_ADD", "DL_SUB", "DL_MUL"][operation as usize]), kind::INT),
        };
        self.temporaries += 1;
        let result = format!("t{}", self.temporaries);
        self.line(format!("{} {result};", c_type(kinds)));
        self.line(format!("if ({tests}) {{"));
        self.line(format!("{result} = {};", convert(&whole, gives, kinds)));
        self.line("} else {".into());
        self.line(format!("{result} = {};", convert(&call, kind::ANY, kinds)));
        self.release(&a);
        self.release(&b);
        self.line("}".into());
        Ok(Held(result, kinds))
    }

    /// An end of `numbers from`, as a whole number.
    fn whole(&mut self, end: &Held, site: u64, _operation: u64, _a: &Held, _b: &Held) -> String {
        if end.1 == kind::INT {
            return self.temporary(kind::INT, end.0.clone()).0;
        }
        let place = self.place(site);
        self.temporary(kind::INT, format!("dl_end({}, {place})", boxed(&end.0, end.1))).0
    }

    fn word(&mut self, code: u64, arguments: &[Expression]) -> Result<Held, String> {
        match code {
            LITERAL if arguments.is_empty() => Ok(self.temporary(kind::LIST, "dl_list_new()".into())),
            ASK => later("this way of asking"),
            _ => later(&format!("word number {code}, which has no C body")),
        }
    }

    /// A word a library writes in C: the version that takes the values it is given,
    /// chosen here where their kinds say which, and while running where they don't.
    fn library(&mut self, number: usize, site: u64, arguments: &[Expression], result: Kinds) -> Result<Held, String> {
        let program = self.program;
        let word = &program.words[number];
        let values = arguments.iter().map(|argument| self.expression(argument)).collect::<Result<Vec<_>, _>>()?;
        let kinds: Vec<Kinds> = values.iter().map(|value| value.1).collect();
        let items: Vec<Kinds> = arguments.iter().map(|argument| self.held(argument)).collect();
        if kinds.contains(&0) {
            self.line("dl_said(\"the translator was wrong about what a list or table holds\");".into());
            values.iter().for_each(|value| self.release(value));
            return Ok(Held("0".into(), 0));
        }
        self.temporaries += 1;
        let given = format!("t{}", self.temporaries);
        self.line(format!("{} {given} = {{0}};", c_type(result)));
        let chosen = word.chosen(&kinds, &items);
        for (position, (version_number, certain)) in chosen.iter().enumerate() {
            let version = &word.versions[*version_number];
            self.used.insert((number, *version_number));
            let tests: Vec<String> = values
                .iter()
                .enumerate()
                .filter(|(n, value)| value.1 & !version.takes(*n, items[*n]) != 0)
                .map(|(n, value)| format!("({}u >> {}.tag & 1)", version.takes(n, items[n]), value.0))
                .collect();
            let before = if position == 0 { "" } else { "else " };
            match certain {
                true => self.line(format!("{before}{{")),
                false => self.line(format!("{before}if ({}) {{", tests.join(" && "))),
            }
            let mut passed: Vec<String> = values
                .iter()
                .zip(&version.taken)
                .map(|(value, taken)| match taken {
                    Type::Value | Type::Same => boxed(&value.0, value.1),
                    taken => convert(&value.0, value.1, taken.kinds()),
                })
                .collect();
            if version.needs_place() {
                passed.push(self.place(site));
            }
            let call = format!("word{number}_{version_number}({})", passed.join(", "));
            match version.gives {
                Type::Fails => self.line(format!("{call};")),
                Type::Nothing => {
                    self.line(format!("{call};"));
                    self.line(format!("{given} = {};", convert("0", kind::NONE, result)));
                }
                // what came out of a list or table is of a kind the analysis found
                gives if version.or_nothing || matches!(gives, Type::Value | Type::Same) => {
                    let expected = if result == 0 { kind::ANY } else { result };
                    self.line(format!("{given} = {};", convert(&format!("dl_expect({call}, {expected})"), kind::ANY, result)));
                }
                gives => self.line(format!("{given} = {};", convert(&call, gives.kinds(), result))),
            }
            self.line("}".into());
        }
        if !chosen.last().is_some_and(|(_, certain)| *certain) {
            let place = self.place(site);
            let before = if chosen.is_empty() { "" } else { "else " };
            self.line(format!("{before}dl_raised({place}, \"TypeError\", \"the word takes no such values\");"));
        }
        values.iter().for_each(|value| self.release(value));
        Ok(Held(given, result))
    }

    /// `for each` over a range: both ends included, counting either way.
    fn count(&mut self, number: usize, items: &Held, step: &Expression) -> Result<(), String> {
        let (first, last) = items.0.split_once(':').ok_or("not a range")?;
        self.temporaries += 1;
        let n = format!("n{}", self.temporaries);
        self.line(format!("for (long {n} = {first}, {n}s = {last} >= {first} ? 1 : -1;; {n} += {n}s) {{"));
        self.assign(number, Held(n.clone(), kind::INT))?;
        let value = self.expression(step)?;
        self.release(&value);
        self.line(format!("if ({n} == {last}) break;"));
        self.line("}".into());
        Ok(())
    }

    /// `for each` over a list, a table or a text. `held` is what a list can hold.
    fn each(&mut self, site: u64, number: usize, items: Held, held: Kinds, step: &Expression) -> Result<(), String> {
        // what comes out: what a list holds, or a table's names or a text's letters
        let list = items.1 & kind::LIST != 0;
        let out = if list { held } else { 0 } | if items.1 & (kind::TEXT | kind::TABLE) != 0 { kind::TEXT } else { 0 };
        let out = if items.1 & !(kind::LIST | kind::TEXT | kind::TABLE) != 0 { kind::ANY } else { out };
        let place = self.place(site);
        self.temporaries += 1;
        let n = format!("n{}", self.temporaries);
        // a list of whole numbers or of texts is read as it is kept
        let plain = match (items.1, held) {
            (kind::LIST, kind::INT) => Some(format!("dl_list_int_at({}, {n})", items.0)),
            (kind::LIST, kind::TEXT) => Some(format!("dl_text_keep(dl_list_text_at({}, {n}))", items.0)),
            _ => None,
        };
        let item = match plain {
            Some(read) => {
                self.line(format!("for (long {n} = 0; {n} < dl_list_length({}); {n}++) {{", items.0));
                Held(read, held)
            }
            None => {
                self.line(format!("{{ size_t {n} = 0, {n}s = 0; dl_value {n}i; (void){n}s;"));
                if items.1 == kind::LIST {
                    self.line(format!("while (dl_next_in({}, &{n}, &{n}i)) {{", items.0));
                } else {
                    let source = boxed(&items.0, items.1);
                    self.line(format!("while (dl_next({source}, &{n}, &{n}s, &{n}i, {place})) {{"));
                }
                // a value that is never there is held as nothing
                let value = convert(&format!("dl_expect({n}i, {out})"), kind::ANY, out);
                Held(value, out)
            }
        };
        let plainly = matches!((items.1, held), (kind::LIST, kind::INT | kind::TEXT));
        self.assign(number, item)?;
        if list {
            self.loops.push(number);
        }
        let value = self.expression(step)?;
        self.release(&value);
        if list {
            self.loops.pop();
        }
        self.line(if plainly { "}".into() } else { "} }".into() });
        self.release(&items);
        Ok(())
    }

    fn call(&mut self, function: usize, site: u64, arguments: &[Expression]) -> Result<Held, String> {
        let body = &self.program.functions[function];
        if body.writes.contains(&true) {
            return later("a def that sets one of its arguments");
        }
        let values = arguments.iter().map(|argument| self.expression(argument)).collect::<Result<Vec<_>, _>>()?;
        let place = self.place(site);
        self.line(format!("if (__builtin_expect(depth >= {DEEPEST}, 0)) dl_too_deep({place});"));
        let kinds: Vec<Kinds> = values.iter().map(|value| value.1).collect();
        if kinds.contains(&0) {
            // no value ever gets here: there is no def to call
            self.line("dl_said(\"the translator was wrong about what a list or table holds\");".into());
            values.iter().for_each(|value| self.release(value));
            return Ok(Held("0".into(), 0));
        }
        // one def for each combination of single kinds the arguments can be
        let wanted = combinations(&kinds);
        let instances = wanted
            .iter()
            .map(|parameters| self.types.instance(function, parameters).ok_or("a call whose kinds were not seen"))
            .collect::<Result<Vec<_>, _>>()?;
        let result = instances.iter().fold(0, |all, n| all | self.types.instances[*n].result);
        self.temporaries += 1;
        let given = format!("t{}", self.temporaries);
        self.line(format!("{} {given};", c_type(result)));
        for (position, (parameters, number)) in wanted.iter().zip(&instances).enumerate() {
            let matches: Vec<String> = parameters
                .iter()
                .zip(&kinds)
                .enumerate()
                .filter(|(_, (_, all))| general(**all))
                .map(|(n, (one, _))| format!("{}.tag == {}", values[n].0, one.trailing_zeros()))
                .collect();
            if wanted.len() > 1 {
                let test = if position + 1 == wanted.len() { String::new() } else { format!("if ({}) ", matches.join(" && ")) };
                self.line(format!("{}{test}{{", if position == 0 { "" } else { "else " }));
            }
            let passed: Vec<String> = parameters.iter().zip(&values).map(|(one, value)| convert(&value.0, value.1, *one)).collect();
            let gives = self.types.instances[*number].result;
            let mut all = vec!["depth + 1".to_string()];
            all.extend(passed);
            let call = format!("def{number}({})", all.join(", "));
            if gives == 0 {
                self.line(format!("{call};"));
            } else {
                self.line(format!("{given} = {};", convert(&call, gives, result)));
            }
            if wanted.len() > 1 {
                self.line("}".into());
            }
        }
        values.iter().for_each(|value| self.release(value));
        Ok(Held(given, result))
    }

    /// The kinds the analysis found for an expression of the code being written.
    fn kinds_of(&self, expression: &Expression) -> Kinds {
        self.types.kinds(self.instance, expression)
    }

    /// What the list or table an expression gives can hold.
    fn held(&self, expression: &Expression) -> Kinds {
        self.types.held(self.instance, expression)
    }

    /// The kinds the lines can give besides nothing.
    fn line_kinds(&self, lines: &[Line]) -> Result<Kinds, String> {
        Ok(lines.iter().fold(0, |all, line| all | (self.kinds_of(&line.code) & !kind::NONE)))
    }

    fn lines(&mut self, lines: &[Line], result: Option<Kinds>) -> Result<(), String> {
        for line in lines {
            if line.under.is_some() {
                return later("indented lines");
            }
            let value = self.expression(&line.code)?;
            match result {
                None => {
                    if value.1 != kind::NONE && value.1 != 0 {
                        self.line(format!("dl_result({});", boxed(&value.0, value.1)));
                    }
                    self.release(&value);
                }
                // a line's value replaces the def's, if it has one
                Some(held) => {
                    if value.1 == kind::NONE || value.1 == 0 {
                        continue;
                    }
                    let test = if value.1 & kind::NONE != 0 { format!("if ({}.tag != DL_NONE) ", value.0) } else { String::new() };
                    let release = drop_("result", held).unwrap_or_default();
                    self.line(format!("{test}{{ {release} result = {}; }}", convert(&value.0, value.1, held)));
                }
            }
        }
        Ok(())
    }

    fn signature(&self, number: usize, instance: &Instance) -> String {
        let mut taken = vec!["long depth".to_string()];
        taken.extend(instance.parameters.iter().enumerate().map(|(n, kinds)| format!("{} p{n}", c_type(*kinds))));
        format!("static {} def{number}({})", c_type(instance.result), taken.join(", "))
    }

    /// A def: its value is the value of the last line that has one.
    fn function(&mut self, number: usize, instance: &Instance, body: &Function) -> Result<(), String> {
        self.instance = number;
        self.variables = instance.variables.clone();
        self.parameters = instance.parameters.clone();
        let signature = self.signature(number, instance);
        writeln!(self.out, "{signature} {{").unwrap();
        for (n, kinds) in instance.variables.iter().enumerate() {
            if n < body.parameters {
                self.line(format!("{} v{n} = {};", c_type(*kinds), convert(&format!("p{n}"), instance.parameters[n], *kinds)));
                if let Some(statement) = keep(&format!("v{n}"), *kinds) {
                    self.line(statement);
                }
            } else {
                self.line(format!("{} v{n} = {{0}};", c_type(*kinds)));
            }
        }
        // an earlier line's value is held until a later one replaces it
        let held = instance.result | self.line_kinds(&body.lines)?;
        self.line(format!("{} result = {{0}};", c_type(held)));
        self.lines(&body.lines, Some(held))?;
        for (n, kinds) in instance.variables.iter().enumerate() {
            if let Some(statement) = drop_(&format!("v{n}"), *kinds) {
                self.line(statement);
            }
        }
        self.line(format!("return {};", convert("result", held, instance.result)));
        self.out.push_str("}\n\n");
        Ok(())
    }
}

/// The texts, the sites and Python's table of unprintable characters, from the form
/// the runtime reads (rt_init in runtime/src/lib.rs).
fn tables(program: &Program) -> Result<String, String> {
    let mut words = program.tables.split_ascii_whitespace();
    let mut next = move || words.next().ok_or_else(|| "the tables end early".to_string());
    let number = |word: &str| word.parse::<usize>().map_err(|_| format!("not a number: {word}"));
    let bytes = |word: &str| -> Result<(String, usize), String> {
        let digits = &word.as_bytes()[1..];
        let mut written = String::from("\"");
        for pair in digits.chunks(2) {
            let byte = u8::from_str_radix(std::str::from_utf8(pair).map_err(|e| e.to_string())?, 16).map_err(|e| e.to_string())?;
            write!(written, "\\{byte:03o}").unwrap();
        }
        written.push('"');
        Ok((written, digits.len() / 2))
    };
    let mut out = String::new();
    if next()? != "unprintable" {
        return Err("no table of characters".into());
    }
    let count = number(next()?)?;
    out.push_str("const uint32_t dl_unprintable[][2] = {");
    for _ in 0..count {
        write!(out, "{{{}, {}}},", next()?, next()?).unwrap();
    }
    writeln!(out, "{{0xffffffff, 0xffffffff}}}};\nconst size_t dl_unprintable_count = {count};").unwrap();
    next()?; // digits
    for _ in 0..number(next()?)? {
        next()?;
    }
    next()?; // texts
    let texts = number(next()?)?;
    let mut start = String::new();
    for n in 0..texts {
        let (written, length) = bytes(next()?)?;
        writeln!(start, "    literal[{n}] = dl_text_new({written}, {length});").unwrap();
    }
    writeln!(out, "static dl_text literal[{}];", texts.max(1)).unwrap();
    writeln!(out, "static void start_texts(void) {{\n{start}    dl_live -= {texts}; /* the program's own */\n}}").unwrap();
    next()?; // sites
    for site in 0..number(next()?)? {
        let length = number(next()?)?;
        let mut segments = Vec::new();
        for _ in 0..length {
            segments.push(match next()? {
                "p" => format!("{{1, 0, 0, {}}}", next()?),
                _ => {
                    let (written, length) = bytes(next()?)?;
                    format!("{{0, {written}, {length}, 0}}")
                }
            });
        }
        segments.push("{0, \"\", 0, 0}".into());
        writeln!(out, "static const dl_segment segments{site}[] = {{{}}};\nstatic const dl_site site{site} = {{segments{site}, {length}}};", segments.join(", ")).unwrap();
    }
    Ok(out)
}

const HEAD: &str = r#"#include <stdio.h>
#include "dl.h"

"#;

/// An end of `numbers from` that may not be a whole number already.
const END: &str = r#"static inline long dl_end(dl_value v, dl_where where) {
    dl_value n = dl_operate(0, v, dl_int(0), where);
    if (n.tag != DL_INT) {
        if (n.as.f == (double)(long)n.as.f) return (long)n.as.f;
        dl_raised(where, "TypeError", "'float' object cannot be interpreted as an integer");
    }
    return n.as.i;
}

"#;

pub fn translate(program: &Program) -> Result<String, String> {
    let types = Types::inferred(program, true)?;
    let mut writer = Writer { program, types: &types, out: String::new(), temporaries: 0, variables: Vec::new(), parameters: Vec::new(), loops: Vec::new(), instance: PROGRAM, places: BTreeMap::new(), used: BTreeSet::new() };
    writer.out.push_str(HEAD);
    writer.out.push_str(&tables(program)?);
    writer.out.push('\n');
    writer.out.push_str(END);
    for (number, instance) in types.instances.iter().enumerate() {
        let signature = writer.signature(number, instance);
        writeln!(writer.out, "{signature};").unwrap();
    }
    writer.out.push('\n');
    let before = writer.out.len();
    for (number, instance) in types.instances.iter().enumerate() {
        writer.function(number, instance, &program.functions[instance.function])?;
    }
    writer.instance = PROGRAM;
    writer.variables = types.main.clone();
    writer.parameters = Vec::new();
    writer.out.push_str("static void program(void) {\n    long depth = 0;\n    start_texts();\n");
    for (n, kinds) in types.main.iter().enumerate() {
        writer.line(format!("{} v{n} = {{0}};", c_type(*kinds)));
    }
    writer.lines(&program.main.lines, None)?;
    for (n, kinds) in types.main.iter().enumerate() {
        if let Some(statement) = drop_(&format!("v{n}"), *kinds) {
            writer.line(statement);
        }
    }
    writer.line(format!("for (size_t n = 0; n < {}; n++) {{ literal[n].owner->count = 1; dl_live++; dl_text_drop(literal[n]); }}", literals(program)));
    writer.out.push_str("}\n\n");
    let mut ahead: String = writer.used.iter().map(|(word, version)| c_word(*word, *version, &program.words[*word].versions[*version], &program.words[*word].name)).collect();
    ahead.extend(writer.places.values().cloned());
    writer.out.insert_str(before, &ahead);
    writeln!(writer.out, "int main(void) {{ return dl_run(program, {}); }}", types.recursive(program)).unwrap();
    Ok(writer.out)
}

/// One version of a library word as a C function. It borrows what it is given, and
/// what it gives is the caller's.
fn c_word(word: usize, number: usize, version: &Version, name: &str) -> String {
    let c = |taken: &Type| if matches!(taken, Type::Value | Type::Same) { "dl_value" } else { c_type(taken.kinds()) };
    let gives = match version.gives {
        Type::Fails => "_Noreturn void",
        Type::Nothing => "void",
        _ if version.or_nothing => "dl_value",
        ref gives => c(gives),
    };
    let mut taken: Vec<String> = version.taken.iter().enumerate().map(|(n, taken)| format!("{} A{n}", c(taken))).collect();
    if version.needs_place() {
        taken.push("dl_where where".into());
    }
    let taken = if taken.is_empty() { "void".into() } else { taken.join(", ") };
    format!("/* {} */\nstatic {gives} word{word}_{number}({taken}) {{\n{}\n}}\n", name.replace("*/", "* /"), version.code)
}

fn literals(program: &Program) -> usize {
    program.texts
}
