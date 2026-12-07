//! Machine code for a program, with Cranelift.
//!
//! A value is three words (tag, x, y; see the runtime). Where only one kind is
//! possible (types.rs), the tag is not kept, and y only for a range. A function
//! takes how deep the calls are and its arguments, and gives one value; one tagged
//! ERROR goes straight back up. A function that sets arguments also takes where to
//! leave them, and its caller puts them back in the variables it gave.
//!
//! A value that refers to an object is counted: working out an expression gives a
//! reference of the receiver's, a variable holds one, and a def takes over those of
//! its arguments. Nothing is released on the way out of an error, which ends the
//! program. Where no such kind is possible, no code is written for any of this.

use std::collections::HashMap;

use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::{AbiParam, InstBuilder, MemFlagsData, Signature, StackSlotData, StackSlotKind, Value};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_module::{DataDescription, FuncId, Linkage, Module};
use cranelift_object::{ObjectBuilder, ObjectModule};

use crate::input::{Expression, Function, Line, Make, Program};
use crate::types::{self as kind, only, Instance, Kinds, Types};

const NONE: i64 = 0;
const BOOL: i64 = 1;
const INT: i64 = 2;
const FLOAT: i64 = 3;
const ERROR: i64 = 8;

// library words the code asks for itself, as the runtime numbers them
const APPEND: u64 = 34;
const LITERAL: u64 = 36;
const ASK: u64 = 37;
const ASK_MANY: u64 = 38;

// an answer: none, or a truth
const UNANSWERED: i64 = 0;
const FALSE: i64 = 1;
const TRUE: i64 = 2;

/// Calls inside calls before a program is taken never to finish.
const DEEPEST: i64 = 10_000;

const WORD: cranelift_codegen::ir::Type = cranelift_codegen::ir::types::I64;

/// A value in registers, and the kinds it can be.
#[derive(Clone, Copy)]
struct Triple(Value, Value, Value, Kinds);

/// A loop whose name is an item of a list: setting the variable replaces the item.
/// Each is the address of what the runtime keeps for the loop.
#[derive(Clone, Copy)]
struct Loop {
    variable: usize,
    items: Value,
    cursor: Value,
    held: Value,
}

/// A variable: only the words its kinds need.
#[derive(Clone, Copy)]
struct Slots {
    tag: Option<Variable>,
    x: Variable,
    y: Option<Variable>,
    kinds: Kinds,
}

fn has_tag(kinds: Kinds) -> bool {
    only(kinds).is_none()
}

fn has_y(kinds: Kinds) -> bool {
    kinds == 0 || kinds & kind::RANGE != 0
}

/// The words an argument of these kinds is passed in.
fn passed(kinds: Kinds) -> usize {
    1 + has_tag(kinds) as usize + has_y(kinds) as usize
}

/// The words a value of these kinds is returned in: always a tag, which may say ERROR.
fn returned(kinds: Kinds) -> usize {
    2 + has_y(kinds) as usize
}

fn error(problem: impl std::fmt::Display) -> String {
    format!("code generation: {problem}")
}

struct Runtime {
    init: FuncId,
    word: FuncId,
    retain: FuncId,
    release: FuncId,
    keep: FuncId,
    next: FuncId,
    replace: FuncId,
    too_deep: FuncId,
    truth: FuncId,
    say: FuncId,
    result: FuncId,
    unanswered: FuncId,
    fail: FuncId,
    stop: FuncId,
}

fn signature(module: &ObjectModule, takes: usize, gives: usize) -> Signature {
    let mut signature = module.make_signature();
    signature.params = vec![AbiParam::new(WORD); takes];
    signature.returns = vec![AbiParam::new(WORD); gives];
    signature
}

pub fn compile(program: &Program) -> Result<Vec<u8>, String> {
    let mut flags = settings::builder();
    for (name, value) in [("opt_level", "speed"), ("is_pic", "true"), ("enable_multi_ret_implicit_sret", "true"),
                          // where a loop falls in memory changes its speed: each function
                          // starts a line of the processor's, so unrelated code cannot move it
                          ("log2_min_function_alignment", "6")] {
        flags.set(name, value).map_err(error)?;
    }
    let target = cranelift_native::builder().map_err(error)?.finish(settings::Flags::new(flags)).map_err(error)?;
    let builder = ObjectBuilder::new(target, "program", cranelift_module::default_libcall_names()).map_err(error)?;
    let mut module = ObjectModule::new(builder);

    let mut import = |name: &str, takes: usize, gives: usize| {
        let signature = signature(&module, takes, gives);
        module.declare_function(name, Linkage::Import, &signature).map_err(error)
    };
    let runtime = Runtime {
        init: import("rt_init", 3, 0)?,
        word: import("rt_word", 6, 0)?,
        retain: import("rt_retain", 2, 0)?,
        release: import("rt_release", 2, 0)?,
        keep: import("rt_keep", 2, 1)?,
        next: import("rt_next", 6, 1)?,
        replace: import("rt_replace", 4, 0)?,
        too_deep: import("rt_too_deep", 2, 0)?,
        truth: import("rt_truth", 1, 1)?,
        say: import("rt_say", 1, 0)?,
        result: import("rt_result", 1, 0)?,
        unanswered: import("rt_unanswered", 0, 0)?,
        fail: import("rt_fail", 1, 0)?,
        stop: import("rt_stop", 2, 0)?,
    };

    let types = Types::infer(program)?;
    let leaves = kind::leaving(program);
    let mut functions = Vec::new();
    for (number, instance) in types.instances.iter().enumerate() {
        let writes = program.functions[instance.function].writes.contains(&true);
        let takes = 1 + instance.parameters.iter().map(|kinds| passed(*kinds)).sum::<usize>() + writes as usize;
        // a def that can leave its caller an answer gives it after its value
        let signature = signature(&module, takes, returned(instance.result) + leaves[instance.function] as usize);
        let id = module.declare_function(&format!("dl_def_{number}"), Linkage::Local, &signature).map_err(error)?;
        functions.push((id, signature));
    }
    let main_signature = signature(&module, 0, 1);
    let main = module.declare_function("dl_main", Linkage::Export, &main_signature).map_err(error)?;

    let tables = module.declare_data("dl_tables", Linkage::Local, false, false).map_err(error)?;
    let mut data = DataDescription::new();
    data.define(program.tables.as_bytes().to_vec().into_boxed_slice());
    module.define_data(tables, &data).map_err(error)?;

    // where the runtime puts each of the program's texts when it starts
    let texts = module.declare_data("dl_literals", Linkage::Local, true, false).map_err(error)?;
    let mut data = DataDescription::new();
    data.define_zeroinit(8 * program.texts.max(1));
    data.set_align(8);
    module.define_data(texts, &data).map_err(error)?;

    let recursive = module.declare_data("dl_recursive", Linkage::Export, false, false).map_err(error)?;
    let mut data = DataDescription::new();
    data.define(Box::new([types.recursive(program) as u8]));
    module.define_data(recursive, &data).map_err(error)?;

    let ids: Vec<FuncId> = functions.iter().map(|(id, _)| *id).collect();
    let mut context = module.make_context();
    let mut shared = FunctionBuilderContext::new();
    let lines = Instance { function: 0, parameters: Vec::new(), variables: types.main.clone(), result: kind::NONE };
    let bodies = types.instances.iter().zip(&functions).map(|(instance, (id, signature))| {
        (&program.functions[instance.function], instance, *id, signature.clone(), false)
    });
    for (body, instance, id, signature, is_main) in bodies.chain([(&program.main, &lines, main, main_signature, true)]) {
        context.func.signature = signature;
        let config = module.target_config();
        {
            let builder = FunctionBuilder::new(&mut context.func, &mut shared);
            let mut writer = Writer { module: &mut module, builder, runtime: &runtime, types: &types, program, functions: &ids, instance,
                                      texts, imported: HashMap::new(), variables: Vec::new(), parameters: Vec::new(), loops: Vec::new(), depth: None, gives: instance.result, back: None, is_main,
                                      leaves: &leaves, leaving: !is_main && leaves[instance.function], before: None, answer: None, known: HashMap::new() };
            if is_main {
                writer.main(body, tables, program.tables.len())?;
            } else {
                writer.function(body)?;
            }
            writer.builder.seal_all_blocks();
            writer.builder.finalize(config);
        }
        module.define_function(id, &mut context).map_err(|problem| error(format!("{problem:?}")))?;
        module.clear_context(&mut context);
    }
    module.finish().emit().map_err(error)
}

/// The variables some line needs to know whether a line has set.
fn asked(lines: &[Line]) -> Vec<usize> {
    fn walk(expression: &Expression, found: &mut Vec<usize>) {
        found.extend(expression.asks_whether_set());
        expression.parts().into_iter().for_each(|part| walk(part, found));
    }
    fn all(lines: &[Line], found: &mut Vec<usize>) {
        for line in lines {
            walk(&line.code, found);
            if let Some((_, under)) = &line.under {
                all(under, found);
            }
        }
    }
    let mut found = Vec::new();
    all(lines, &mut found);
    found.sort_unstable();
    found.dedup();
    found
}

/// A def small enough to write where it is called: one line that only works on its
/// arguments, so it calls nothing and sets nothing.
fn small(function: &Function) -> bool {
    if function.lines.iter().any(|line| line.under.is_some()) {
        return false;
    }
    fn size(expression: &Expression) -> Option<usize> {
        Some(match expression {
            Expression::None | Expression::Bool(_) | Expression::Int(_) | Expression::Float(_) | Expression::Text(_) | Expression::Variable(_) => 1,
            Expression::Operate(_, _, a, b) => 1 + size(a)? + size(b)?,
            _ => return None,
        })
    }
    function.lines.len() == 1 && function.variables == function.parameters && size(&function.lines[0].code).is_some_and(|size| size <= 16)
}

struct Writer<'a, 'b> {
    module: &'a mut ObjectModule,
    builder: FunctionBuilder<'b>,
    runtime: &'a Runtime,
    types: &'a Types,
    program: &'a Program<'a>,
    functions: &'a [FuncId],
    instance: &'a Instance,
    imported: HashMap<FuncId, cranelift_codegen::ir::FuncRef>,
    variables: Vec<Slots>,
    parameters: Vec<Triple>, // as the call gave them: errors show these
    texts: cranelift_module::DataId,
    loops: Vec<Loop>, // the loops over lists around the code being written
    depth: Option<Value>,
    gives: Kinds, // what the function being written returns
    back: Option<Value>, // where it leaves the arguments it sets
    is_main: bool,
    leaves: &'a [bool], // which functions can leave their caller an answer
    leaving: bool,      // whether the function being written can
    before: Option<Value>,    // what the line being written can read of the line before
    answer: Option<Variable>, // what it has set itself, where it can set one
    known: HashMap<usize, Variable>, // for variables that may be unset: 1 once a line sets one
}

impl Writer<'_, '_> {
    fn constant(&mut self, n: i64) -> Value {
        self.builder.ins().iconst(WORD, n)
    }

    /// A constant of the kind `tag`.
    fn triple(&mut self, tag: i64, x: i64) -> Triple {
        Triple(self.constant(tag), self.constant(x), self.constant(0), 1 << tag)
    }

    /// No value, after an error.
    fn failed(&mut self) -> Triple {
        Triple(self.constant(ERROR), self.constant(0), self.constant(0), 0)
    }

    fn slots(&mut self, kinds: Kinds) -> Slots {
        let tag = has_tag(kinds).then(|| self.builder.declare_var(WORD));
        let x = self.builder.declare_var(WORD);
        let y = has_y(kinds).then(|| self.builder.declare_var(WORD));
        Slots { tag, x, y, kinds }
    }

    fn store(&mut self, slots: Slots, value: Triple) {
        if let Some(tag) = slots.tag {
            self.builder.def_var(tag, value.0);
        }
        self.builder.def_var(slots.x, value.1);
        if let Some(y) = slots.y {
            self.builder.def_var(y, value.2);
        }
    }

    fn load(&mut self, slots: Slots) -> Triple {
        let x = self.builder.use_var(slots.x);
        let tag = slots.tag.map(|tag| self.builder.use_var(tag));
        let y = slots.y.map(|y| self.builder.use_var(y));
        self.assemble(slots.kinds, tag, x, y)
    }

    /// A value from the words its kinds have, the others filled in.
    fn assemble(&mut self, kinds: Kinds, tag: Option<Value>, x: Value, y: Option<Value>) -> Triple {
        let tag = match tag {
            Some(tag) => tag,
            None => self.constant(only(kinds).expect("one kind")),
        };
        let y = match y {
            Some(y) => y,
            None => self.constant(0),
        };
        Triple(tag, x, y, kinds)
    }

    fn call(&mut self, function: FuncId, arguments: &[Value]) -> Vec<Value> {
        let reference = match self.imported.get(&function) {
            Some(reference) => *reference,
            None => {
                let reference = self.module.declare_func_in_func(function, self.builder.func);
                self.imported.insert(function, reference);
                reference
            }
        };
        let call = self.builder.ins().call(reference, arguments);
        self.builder.inst_results(call).to_vec()
    }

    /// One more reference to a value, where it can refer to an object.
    fn retain(&mut self, value: Triple) {
        if value.3 & kind::HEAP != 0 {
            self.call(self.runtime.retain, &[value.0, value.1]);
        }
    }

    /// One reference less.
    fn release(&mut self, value: Triple) {
        if value.3 & kind::HEAP != 0 {
            self.call(self.runtime.release, &[value.0, value.1]);
        }
    }

    /// What keeping `value` keeps: a list or table of its own.
    fn keep(&mut self, value: Triple) -> Triple {
        if value.3 & (kind::LIST | kind::TABLE) == 0 {
            return value;
        }
        let x = self.call(self.runtime.keep, &[value.0, value.1])[0];
        self.release(value);
        Triple(value.0, x, value.2, value.3)
    }

    /// One of the program's texts, which are never freed.
    fn text(&mut self, index: u64) -> Triple {
        let global = self.module.declare_data_in_func(self.texts, self.builder.func);
        let pointer = self.module.target_config().pointer_type();
        let address = self.builder.ins().symbol_value(pointer, global);
        let x = self.builder.ins().load(WORD, MemFlagsData::trusted(), address, 8 * index as i32);
        self.assemble(kind::TEXT, None, x, None)
    }

    /// A reference to what variable `number` holds.
    fn read(&mut self, number: usize) -> Result<Triple, String> {
        let slots = self.variable(number)?;
        let value = self.load(slots);
        self.retain(value);
        Ok(value)
    }

    /// Set variable `number`, which takes over the reference to `value`.
    fn assign(&mut self, number: usize, value: Triple) -> Result<(), String> {
        let slots = self.variable(number)?;
        if slots.kinds & kind::HEAP != 0 {
            let old = self.load(slots);
            self.release(old);
        }
        self.store(slots, value);
        if let Some(known) = self.known.get(&number).copied() {
            let set = self.constant(1);
            self.builder.def_var(known, set);
        }
        let named: Vec<Loop> = self.loops.iter().filter(|each| each.variable == number).copied().collect();
        for each in named {
            let stored = self.load(slots);
            let new = self.spill(&[stored]);
            let after = self.builder.ins().load(WORD, MemFlagsData::trusted(), each.cursor, 0);
            self.call(self.runtime.replace, &[each.items, after, each.held, new]);
        }
        Ok(())
    }

    /// A value of these kinds from the three words at `address`.
    fn fetch(&mut self, address: Value, kinds: Kinds) -> Triple {
        let words: Vec<Value> = (0..3).map(|n| self.builder.ins().load(WORD, MemFlagsData::trusted(), address, 8 * n)).collect();
        self.assemble(kinds, has_tag(kinds).then_some(words[0]), words[1], Some(words[2]))
    }

    /// Room on the stack, filled with zeros: its address.
    fn room(&mut self, words: u32) -> Value {
        let slot = self.builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, 8 * words, 3));
        let pointer = self.module.target_config().pointer_type();
        let zero = self.constant(0);
        for n in 0..words {
            self.builder.ins().stack_store(pointer, zero, slot, 8 * n as i32);
        }
        self.builder.ins().stack_addr(pointer, slot, 0)
    }

    /// A call of a library word, which borrows its arguments.
    fn word(&mut self, code: u64, site: u64, arguments: &[Triple], kinds: Kinds) -> Triple {
        let given = self.spill(arguments);
        let parameters = self.parameters_address();
        let out = self.room(3);
        let count = self.constant(arguments.len() as i64);
        let (code, site) = (self.constant(code as i64), self.constant(site as i64));
        self.call(self.runtime.word, &[code, site, given, count, parameters, out]);
        let words: Vec<Value> = (0..3).map(|n| self.builder.ins().load(WORD, MemFlagsData::trusted(), out, 8 * n)).collect();
        self.check(Triple(words[0], words[1], words[2], kinds));
        self.assemble(kinds, has_tag(kinds).then_some(words[0]), words[1], Some(words[2]))
    }

    /// Values written where the runtime can read them: their address.
    fn spill(&mut self, values: &[Triple]) -> Value {
        let size = 24 * values.len().max(1) as u32;
        let slot = self.builder.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, size, 3));
        let pointer = self.module.target_config().pointer_type();
        for (n, value) in values.iter().enumerate() {
            for (part, word) in [value.0, value.1, value.2].into_iter().enumerate() {
                self.builder.ins().stack_store(pointer, word, slot, (24 * n + 8 * part) as i32);
            }
        }
        self.builder.ins().stack_addr(pointer, slot, 0)
    }

    fn parameters_address(&mut self) -> Value {
        let parameters = self.parameters.clone();
        self.spill(&parameters)
    }

    fn is(&mut self, tag: Value, kind: i64) -> Value {
        self.builder.ins().icmp_imm_s(IntCC::Equal, tag, kind)
    }

    /// Go on in a new block when `condition` holds, elsewhere in the returned one.
    fn branch(&mut self, condition: Value) -> cranelift_codegen::ir::Block {
        let yes = self.builder.create_block();
        let no = self.builder.create_block();
        self.builder.ins().brif(condition, yes, &[], no, &[]);
        self.builder.switch_to_block(yes);
        no
    }

    /// The block being written almost never runs: keep it out of the way.
    fn rarely(&mut self) {
        let block = self.builder.current_block().unwrap();
        self.builder.set_cold_block(block);
    }

    /// Leave with the error whose message the runtime has.
    fn give_up(&mut self) {
        if self.is_main {
            let one = self.constant(1);
            self.builder.ins().return_(&[one]);
        } else {
            let failed = self.failed();
            let none = self.constant(UNANSWERED);
            self.give(failed, none);
        }
    }

    fn check(&mut self, value: Triple) {
        let failed = self.is(value.0, ERROR);
        let fine = self.branch(failed);
        self.rarely();
        self.give_up();
        self.builder.switch_to_block(fine);
    }

    /// Return `value` from a def, and the answer it leaves where it can leave one.
    fn give(&mut self, value: Triple, answer: Value) {
        let mut words = vec![value.0, value.1, value.2];
        words.truncate(returned(self.gives));
        if self.leaving {
            words.push(answer);
        }
        self.builder.ins().return_(&words);
    }

    fn start(&mut self, body: &Function) {
        let entry = self.builder.create_block();
        self.builder.append_block_params_for_function_params(entry);
        self.builder.switch_to_block(entry);
        let given = self.builder.block_params(entry).to_vec();
        if !self.is_main {
            self.depth = Some(given[0]);
            let mut words = given[1..].iter().copied();
            let mut word = || words.next().expect("a word of a parameter");
            for kinds in &self.instance.parameters {
                let tag = has_tag(*kinds).then(&mut word);
                let x = word();
                let y = has_y(*kinds).then(&mut word);
                let value = self.assemble(*kinds, tag, x, y);
                self.parameters.push(value);
            }
            if body.writes.contains(&true) {
                self.back = Some(word());
            }
        }
        for number in 0..body.variables {
            let slots = self.slots(self.instance.variables[number]);
            let value = match self.parameters.get(number) {
                Some(value) => {
                    let value = *value;
                    // the variable takes over the argument; where it is set, errors
                    // still show what was given
                    if body.writes[number] {
                        self.retain(value);
                    }
                    value
                }
                // never read before a line sets it
                None => self.triple(NONE, 0),
            };
            self.store(slots, value);
            self.variables.push(slots);
        }
        for number in asked(&body.lines) {
            let known = self.builder.declare_var(WORD);
            let given = self.constant((number < self.parameters.len()) as i64);
            self.builder.def_var(known, given);
            self.known.insert(number, known);
        }
    }

    /// Go on in a new block where a line has set variable `number`, elsewhere in the
    /// returned one.
    fn if_set(&mut self, number: usize) -> Result<cranelift_codegen::ir::Block, String> {
        let known = *self.known.get(&number).ok_or_else(|| error("a variable not seen to be asked about"))?;
        let set = self.builder.use_var(known);
        Ok(self.branch(set))
    }

    /// Variable `number` becomes an empty list where no line has set it.
    fn make_list(&mut self, number: usize, site: u64) -> Result<(), String> {
        let unset = self.if_set(number)?;
        let join = self.builder.create_block();
        self.builder.ins().jump(join, &[]);
        self.builder.switch_to_block(unset);
        let list = self.word(LITERAL, site, &[], kind::LIST);
        self.assign(number, list)?;
        self.builder.ins().jump(join, &[]);
        self.builder.switch_to_block(join);
        Ok(())
    }

    /// A def: its value is the value of the last line that has one.
    fn function(&mut self, body: &Function) -> Result<(), String> {
        self.start(body);
        // an earlier line's value is held until a later one replaces it, so the slot
        // takes every line's kinds, not only those the def can end with
        let held = self.gives | self.line_kinds(&body.lines)?;
        let result = self.slots(held);
        let nothing = self.triple(NONE, 0);
        self.store(result, nothing);
        let unanswered = self.constant(UNANSWERED);
        let answer = self.block(&body.lines, unanswered, Some(result))?;
        // the arguments it sets go back to the caller; what the others hold ends here
        for number in 0..body.variables {
            let slots = self.variable(number)?;
            let value = self.load(slots);
            if body.writes.get(number) == Some(&true) {
                let back = self.back.ok_or_else(|| error("nowhere to leave an argument"))?;
                for (part, word) in [value.0, value.1, value.2].into_iter().enumerate() {
                    self.builder.ins().store(MemFlagsData::trusted(), word, back, (24 * number + 8 * part) as i32);
                }
                let given = self.parameters[number];
                self.release(given);
            } else {
                self.release(value);
            }
        }
        let value = self.load(result);
        self.give(value, answer);
        Ok(())
    }

    /// The kinds the lines, and the lines under them, can give besides nothing.
    fn line_kinds(&self, lines: &[Line]) -> Result<Kinds, String> {
        let mut kinds = 0;
        for line in lines {
            kinds |= self.kinds_of(&line.code)? & !kind::NONE;
            if let Some((_, under)) = &line.under {
                kinds |= self.line_kinds(under)?;
            }
        }
        Ok(kinds)
    }

    /// The lines of one level. `held` is what the first can read; each leaves its level
    /// only the answer it set itself. A def's lines give `result` its value, the
    /// program's show theirs. Gives what the last line left.
    fn block(&mut self, lines: &[Line], mut held: Value, result: Option<Slots>) -> Result<Value, String> {
        for line in lines {
            let outer = (self.before, self.answer);
            self.before = Some(held);
            self.answer = None;
            if kind::sets(&line.code, self.leaves) {
                let answer = self.builder.declare_var(WORD);
                let none = self.constant(UNANSWERED);
                self.builder.def_var(answer, none);
                self.answer = Some(answer);
            }
            let value = self.expression(&line.code)?;
            match result {
                Some(result) => self.keep_result(result, value),
                None => {
                    let address = self.spill(&[value]);
                    self.call(self.runtime.result, &[address]);
                    self.release(value);
                }
            }
            held = match self.answer {
                Some(answer) => self.builder.use_var(answer),
                None => self.constant(UNANSWERED),
            };
            (self.before, self.answer) = outer;
            if let Some((message, under)) = &line.under {
                self.under(held, *message, under, result)?;
            }
        }
        Ok(held)
    }

    /// The lines under a line that left `answer`.
    fn under(&mut self, answer: Value, message: u64, lines: &[Line], result: Option<Slots>) -> Result<(), String> {
        let none = self.is(answer, UNANSWERED);
        let answered = self.branch(none);
        self.rarely();
        let text = self.text(message);
        self.call(self.runtime.fail, &[text.1]);
        self.give_up();
        self.builder.switch_to_block(answered);
        let holds = self.is(answer, TRUE);
        let done = self.branch(holds);
        let unanswered = self.constant(UNANSWERED);
        self.block(lines, unanswered, result)?;
        self.builder.ins().jump(done, &[]);
        self.builder.switch_to_block(done);
        Ok(())
    }

    /// A line's value replaces the def's, if it has one.
    fn keep_result(&mut self, result: Slots, value: Triple) {
        if value.3 & kind::NONE == 0 {
            self.replace_result(result, value);
        } else if value.3 != kind::NONE {
            let has_none = self.is(value.0, NONE);
            let done = self.builder.create_block();
            let keep = self.builder.create_block();
            self.builder.ins().brif(has_none, done, &[], keep, &[]);
            self.builder.switch_to_block(keep);
            self.replace_result(result, value);
            self.builder.ins().jump(done, &[]);
            self.builder.switch_to_block(done);
        }
    }

    /// The running line sets its answer.
    fn set_answer(&mut self, answer: Value) -> Result<(), String> {
        let variable = self.answer.ok_or_else(|| error("a line that was not seen to set an answer"))?;
        self.builder.def_var(variable, answer);
        Ok(())
    }

    /// `is not ?`: the opposite of the answer the line can read.
    fn is_not(&mut self) -> Result<(), String> {
        let variable = self.answer.ok_or_else(|| error("a line that was not seen to set an answer"))?;
        let own = self.builder.use_var(variable);
        let before = self.before.ok_or_else(|| error("no line"))?;
        let unset = self.is(own, UNANSWERED);
        let read = self.builder.ins().select(unset, before, own);
        let none = self.is(read, UNANSWERED);
        let answered = self.branch(none);
        self.rarely();
        self.call(self.runtime.unanswered, &[]);
        self.give_up();
        self.builder.switch_to_block(answered);
        let both = self.constant(FALSE + TRUE);
        let opposite = self.builder.ins().isub(both, read);
        self.set_answer(opposite)
    }

    fn replace_result(&mut self, result: Slots, value: Triple) {
        if result.kinds & kind::HEAP != 0 {
            let old = self.load(result);
            self.release(old);
        }
        self.store(result, value);
    }

    /// The program's lines: each value is shown.
    fn main(&mut self, body: &Function, tables: cranelift_module::DataId, length: usize) -> Result<(), String> {
        self.start(body);
        let global = self.module.declare_data_in_func(tables, self.builder.func);
        let pointer = self.module.target_config().pointer_type();
        let address = self.builder.ins().symbol_value(pointer, global);
        let length = self.constant(length as i64);
        let global = self.module.declare_data_in_func(self.texts, self.builder.func);
        let texts = self.builder.ins().symbol_value(pointer, global);
        self.call(self.runtime.init, &[address, length, texts]);
        let unanswered = self.constant(UNANSWERED);
        self.block(&body.lines, unanswered, None)?;
        for number in 0..body.variables {
            let slots = self.variable(number)?;
            let value = self.load(slots);
            self.release(value);
        }
        let zero = self.constant(0);
        self.builder.ins().return_(&[zero]);
        Ok(())
    }

    fn variable(&self, number: usize) -> Result<Slots, String> {
        self.variables.get(number).copied().ok_or_else(|| error("no such variable"))
    }

    /// The code that works out `expression`; an error leaves the function.
    fn expression(&mut self, expression: &Expression) -> Result<Triple, String> {
        Ok(match expression {
            Expression::None => self.triple(NONE, 0),
            Expression::Bool(b) => self.triple(BOOL, *b as i64),
            Expression::Int(n) => self.triple(INT, *n),
            Expression::Float(bits) => self.triple(FLOAT, *bits),
            Expression::Text(index) => self.text(*index),
            Expression::Variable(number) => self.read(*number)?,
            Expression::Maybe(number, message) => {
                let unset = self.if_set(*number)?;
                let set = self.builder.current_block().unwrap();
                self.builder.switch_to_block(unset);
                self.rarely();
                let text = self.text(*message);
                self.call(self.runtime.fail, &[text.1]);
                self.give_up();
                self.builder.switch_to_block(set);
                self.read(*number)?
            }
            Expression::Listed(number, site) => {
                self.make_list(*number, *site)?;
                self.read(*number)?
            }
            Expression::Ask(number, site, name) => {
                let name = self.text(*name);
                let value = self.word(ASK, *site, &[name], kind::ASKED);
                self.assign(*number, value)?;
                self.triple(NONE, 0)
            }
            Expression::AskMany(number, them, site, count, name) => {
                let name = self.text(*name);
                let count = self.triple(INT, *count);
                let list = self.word(ASK_MANY, *site, &[count, name], kind::LIST);
                // the two names are for the same list
                if them != number {
                    self.retain(list);
                    self.assign(*them, list)?;
                }
                self.assign(*number, list)?;
                self.triple(NONE, 0)
            }
            Expression::Set(number, value) => {
                let value = self.expression(value)?;
                let value = self.keep(value);
                self.assign(*number, value)?;
                self.triple(NONE, 0)
            }
            Expression::Say(value) => {
                let value = self.expression(value)?;
                let address = self.spill(&[value]);
                self.call(self.runtime.say, &[address]);
                self.release(value);
                self.triple(NONE, 0)
            }
            Expression::Question(value) => {
                let value = self.expression(value)?;
                let truth = self.truth(value);
                let holds = self.builder.ins().icmp_imm_s(IntCC::NotEqual, truth, 0);
                let (yes, no) = (self.constant(TRUE), self.constant(FALSE));
                let answer = self.builder.ins().select(holds, yes, no);
                self.set_answer(answer)?;
                self.triple(NONE, 0)
            }
            Expression::Fail(site) => {
                let parameters = self.parameters_address();
                let site = self.constant(*site as i64);
                self.call(self.runtime.stop, &[site, parameters]);
                self.give_up();
                // what is written after it is never reached
                let after = self.builder.create_block();
                self.builder.switch_to_block(after);
                self.rarely();
                self.failed()
            }
            Expression::IsNot => {
                self.is_not()?;
                self.triple(NONE, 0)
            }
            Expression::Operate(operation, site, a, b) => {
                let a = self.expression(a)?;
                let b = self.expression(b)?;
                self.operate(*operation, *site, a, b)
            }
            Expression::Library(..) => return Err("words written in C are for the back end that writes C".into()),
            Expression::Word(code, site, arguments) => {
                let values = arguments.iter().map(|argument| self.expression(argument)).collect::<Result<Vec<_>, _>>()?;
                let kinds: Vec<Kinds> = values.iter().map(|value| value.3).collect();
                let result = self.word(*code, *site, &values, kind::word(*code, &kinds));
                values.into_iter().for_each(|value| self.release(value));
                result
            }
            Expression::Append(number, make, site, value) => {
                let value = self.expression(value)?;
                let value = self.keep(value);
                match make {
                    Make::Never => {}
                    Make::Always => {
                        let list = self.word(LITERAL, *site, &[], kind::LIST);
                        self.assign(*number, list)?;
                    }
                    Make::IfUnset => self.make_list(*number, *site)?,
                }
                let slots = self.variable(*number)?;
                let list = self.load(slots);
                self.word(APPEND, *site, &[list, value], kind::NONE);
                self.release(value);
                self.triple(NONE, 0)
            }
            Expression::If(condition, then, otherwise) => {
                let condition = self.expression(condition)?;
                let truth = self.truth(condition);
                let kinds = self.kinds_of(then)? | self.kinds_of(otherwise)?;
                let result = self.slots(kinds);
                let join = self.builder.create_block();
                let no = self.branch(truth);
                let value = self.expression(then)?;
                self.store(result, value);
                self.builder.ins().jump(join, &[]);
                self.builder.switch_to_block(no);
                let value = self.expression(otherwise)?;
                self.store(result, value);
                self.builder.ins().jump(join, &[]);
                self.builder.switch_to_block(join);
                self.load(result)
            }
            Expression::Each(site, number, items, step) => {
                let items = self.expression(items)?;
                if items.3 == kind::RANGE {
                    self.count(*number, items, step)?;
                } else {
                    self.each(*site, *number, items, step)?;
                }
                self.triple(NONE, 0)
            }
            Expression::Call(function, site, arguments) => {
                let mut values = arguments.iter().map(|argument| self.expression(argument)).collect::<Result<Vec<_>, _>>()?;
                // a variable is read when the call is made: a later argument may set it
                for (value, argument) in values.iter_mut().zip(arguments) {
                    if let Some(number) = argument.variable() {
                        self.release(*value);
                        *value = self.read(number)?;
                    }
                }
                let depth = match self.depth {
                    Some(depth) => depth,
                    None => self.constant(0),
                };
                let too_deep = self.builder.ins().icmp_imm_s(IntCC::SignedGreaterThanOrEqual, depth, DEEPEST);
                let fine = self.branch(too_deep);
                self.rarely();
                let parameters = self.parameters_address();
                let site = self.constant(*site as i64);
                self.call(self.runtime.too_deep, &[site, parameters]);
                self.give_up();
                self.builder.switch_to_block(fine);
                let kinds: Vec<Kinds> = values.iter().map(|value| value.3).collect();
                let number = self.types.instance(*function, &kinds).ok_or_else(|| error("a call whose kinds were not seen"))?;
                let body = &self.program.functions[*function];
                if small(body) {
                    return self.inline(number, &body.lines[0].code, values);
                }
                let deeper = self.builder.ins().iadd_imm_s(depth, 1);
                let mut given = vec![deeper];
                for value in &values {
                    if has_tag(value.3) {
                        given.push(value.0);
                    }
                    given.push(value.1);
                    if has_y(value.3) {
                        given.push(value.2);
                    }
                }
                let result = self.types.instances[number].result;
                let back = body.writes.contains(&true).then(|| self.spill(&values));
                given.extend(back);
                let gave = self.call(self.functions[number], &given);
                let y = match gave.get(2).filter(|_| returned(result) > 2) {
                    Some(y) => *y,
                    None => self.constant(0),
                };
                let value = Triple(gave[0], gave[1], y, result);
                self.check(value);
                if self.leaves[*function] {
                    // an answer it left is set by this line
                    let left = gave[returned(result)];
                    let variable = self.answer.ok_or_else(|| error("a line that was not seen to set an answer"))?;
                    let own = self.builder.use_var(variable);
                    let none = self.is(left, UNANSWERED);
                    let answer = self.builder.ins().select(none, own, left);
                    self.set_answer(answer)?;
                }
                if let Some(back) = back {
                    let types = self.types;
                    for (position, argument) in arguments.iter().enumerate().filter(|(position, _)| body.writes[*position]) {
                        let address = self.builder.ins().iadd_imm_s(back, 24 * position as i64);
                        let left = self.fetch(address, types.instances[number].variables[position]);
                        match argument.variable() {
                            Some(variable) => self.assign(variable, left)?,
                            None => self.release(left),
                        }
                    }
                }
                // the tag is no longer needed where there is one kind
                self.assemble(result, has_tag(result).then_some(value.0), value.1, Some(value.2))
            }
        })
    }

    /// `for each` over a range, which stays two numbers.
    fn count(&mut self, number: usize, items: Triple, step: &Expression) -> Result<(), String> {
        let (first, last) = (items.1, items.2);
        let up = self.builder.ins().icmp(IntCC::SignedGreaterThanOrEqual, last, first);
        let (one, minus) = (self.constant(1), self.constant(-1));
        let stride = self.builder.ins().select(up, one, minus);
        let current = self.builder.declare_var(WORD);
        self.builder.def_var(current, first);
        let again = self.builder.create_block();
        self.builder.ins().jump(again, &[]);
        self.builder.switch_to_block(again);
        let n = self.builder.use_var(current);
        let item = self.assemble(kind::INT, None, n, None);
        self.assign(number, item)?;
        let value = self.expression(step)?;
        self.release(value);
        // stop at the last number, before stepping past what 64 bits hold
        let n = self.builder.use_var(current);
        let more = self.builder.ins().icmp(IntCC::NotEqual, n, last);
        let done = self.branch(more);
        let next = self.builder.ins().iadd(n, stride);
        self.builder.def_var(current, next);
        self.builder.ins().jump(again, &[]);
        self.builder.switch_to_block(done);
        Ok(())
    }

    /// `for each` over a list, a table or a text.
    fn each(&mut self, site: u64, number: usize, items: Triple, step: &Expression) -> Result<(), String> {
        let list = items.3 & kind::LIST != 0;
        let kinds = kind::item(items.3);
        let source = self.spill(&[items]);
        let cursor = self.room(1);
        let size = self.room(1);
        let held = self.room(3);
        let out = self.room(3);
        let again = self.builder.create_block();
        let body = self.builder.create_block();
        let over = self.builder.create_block();
        let done = self.builder.create_block();
        self.builder.ins().jump(again, &[]);
        self.builder.switch_to_block(again);
        let parameters = self.parameters_address();
        let site = self.constant(site as i64);
        let found = self.call(self.runtime.next, &[source, cursor, size, site, parameters, out])[0];
        let one = self.is(found, 1);
        self.builder.ins().brif(one, body, &[], over, &[]);
        self.builder.switch_to_block(over);
        let none = self.is(found, 0);
        let failed = self.builder.create_block();
        self.builder.ins().brif(none, done, &[], failed, &[]);
        self.builder.switch_to_block(failed);
        self.rarely();
        self.give_up();
        self.builder.switch_to_block(body);
        let item = self.fetch(out, kinds);
        self.assign(number, item)?;
        if list {
            // what the name stands for, kept to find the item again
            let before = self.fetch(held, kinds);
            self.release(before);
            let slots = self.variable(number)?;
            let value = self.load(slots);
            self.retain(value);
            for (part, word) in [value.0, value.1, value.2].into_iter().enumerate() {
                self.builder.ins().store(MemFlagsData::trusted(), word, held, 8 * part as i32);
            }
            self.loops.push(Loop { variable: number, items: source, cursor, held });
        }
        let value = self.expression(step)?;
        self.release(value);
        if list {
            self.loops.pop();
        }
        self.builder.ins().jump(again, &[]);
        self.builder.switch_to_block(done);
        if list {
            // not ANY's tag: nothing is held when there was no item
            let last = self.fetch(held, kind::ANY);
            self.release(last);
        }
        self.release(items);
        Ok(())
    }

    /// A small def's line, written here with the call's values as its arguments:
    /// its errors show them, and go up from here as they would from the call.
    fn inline(&mut self, number: usize, line: &Expression, values: Vec<Triple>) -> Result<Triple, String> {
        let given = values.clone();
        let slots: Vec<Slots> = values
            .iter()
            .map(|value| {
                let slots = self.slots(value.3);
                self.store(slots, *value);
                slots
            })
            .collect();
        let types = self.types;
        let outer = (self.instance, std::mem::replace(&mut self.variables, slots), std::mem::replace(&mut self.parameters, values));
        self.instance = &types.instances[number];
        let value = self.expression(line);
        (self.instance, self.variables, self.parameters) = outer;
        let value = value?;
        given.into_iter().for_each(|argument| self.release(argument));
        Ok(value)
    }

    /// The kinds of an expression not yet written, in this instance.
    fn kinds_of(&self, expression: &Expression) -> Result<Kinds, String> {
        Ok(match expression {
            Expression::None | Expression::Say(_) | Expression::Set(..) | Expression::Each(..) | Expression::Append(..)
            | Expression::Ask(..) | Expression::AskMany(..) | Expression::Question(_) | Expression::IsNot => kind::NONE,
            Expression::Fail(_) => 0,
            Expression::Library(..) => return Err("words written in C are for the back end that writes C".into()),
            Expression::Word(code, _, arguments) => {
                let kinds = arguments.iter().map(|argument| self.kinds_of(argument)).collect::<Result<Vec<_>, _>>()?;
                kind::word(*code, &kinds)
            }
            Expression::Bool(_) => kind::BOOL,
            Expression::Int(_) => kind::INT,
            Expression::Float(_) => kind::FLOAT,
            Expression::Text(_) => kind::TEXT,
            Expression::Variable(number) | Expression::Maybe(number, _) | Expression::Listed(number, _) => {
                *self.instance.variables.get(*number).ok_or_else(|| error("no such variable"))?
            }
            Expression::Operate(which, _, a, b) => kind::operation(*which, self.kinds_of(a)?, self.kinds_of(b)?),
            Expression::If(_, then, otherwise) => self.kinds_of(then)? | self.kinds_of(otherwise)?,
            Expression::Call(function, _, arguments) => {
                let kinds = arguments.iter().map(|argument| self.kinds_of(argument)).collect::<Result<Vec<_>, _>>()?;
                let number = self.types.instance(*function, &kinds).ok_or_else(|| error("a call whose kinds were not seen"))?;
                self.types.instances[number].result
            }
        })
    }

    fn truth(&mut self, value: Triple) -> Value {
        if value.3 == kind::BOOL || value.3 == kind::INT {
            return value.1;
        }
        let result = self.builder.declare_var(WORD);
        let join = self.builder.create_block();
        // BOOL and INT are true when x is not 0; the runtime knows the rest
        let offset = self.builder.ins().iadd_imm_s(value.0, -BOOL);
        let simple = self.builder.ins().icmp_imm_u(IntCC::UnsignedLessThanOrEqual, offset, INT - BOOL);
        let other = self.branch(simple);
        self.builder.def_var(result, value.1);
        self.builder.ins().jump(join, &[]);
        self.builder.switch_to_block(other);
        let address = self.spill(&[value]);
        let truth = self.call(self.runtime.truth, &[address])[0];
        self.release(value);
        self.builder.def_var(result, truth);
        self.builder.ins().jump(join, &[]);
        self.builder.switch_to_block(join);
        self.builder.use_var(result)
    }

    /// Two whole numbers are worked out here; anything else, and a result that
    /// does not fit, by the runtime (operations are numbered as it numbers them).
    fn operate(&mut self, operation: u64, site: u64, a: Triple, b: Triple) -> Triple {
        let kinds = kind::operation(operation, a.3, b.3);
        let result = self.slots(kinds);
        let join = self.builder.create_block();
        let slow = self.builder.create_block();
        let compare = match operation {
            4 => Some(IntCC::SignedLessThan),
            5 => Some(IntCC::SignedGreaterThan),
            6 => Some(IntCC::SignedLessThanOrEqual),
            7 => Some(IntCC::SignedGreaterThanOrEqual),
            8 => Some(IntCC::Equal),
            _ => None,
        };
        let possible = a.3 & kind::INT != 0 && b.3 & kind::INT != 0;
        if (operation <= 2 || compare.is_some()) && possible {
            if a.3 != kind::INT || b.3 != kind::INT {
                let left = self.is(a.0, INT);
                let right = self.is(b.0, INT);
                let both = self.builder.ins().band(left, right);
                let whole = self.builder.create_block();
                self.builder.ins().brif(both, whole, &[], slow, &[]);
                self.builder.switch_to_block(whole);
            }
            if let Some(condition) = compare {
                let holds = self.builder.ins().icmp(condition, a.1, b.1);
                let holds = self.builder.ins().uextend(WORD, holds);
                let value = self.assemble(kind::BOOL, None, holds, None);
                self.store(result, value);
                self.builder.ins().jump(join, &[]);
            } else {
                let (value, overflowed) = match operation {
                    0 => self.builder.ins().sadd_overflow(a.1, b.1),
                    1 => self.builder.ins().ssub_overflow(a.1, b.1),
                    _ => self.builder.ins().smul_overflow(a.1, b.1),
                };
                let value = self.assemble(kind::INT, None, value, None);
                self.store(result, value);
                self.builder.ins().brif(overflowed, slow, &[], join, &[]);
            }
        } else {
            self.builder.ins().jump(slow, &[]);
        }
        self.builder.switch_to_block(slow);
        self.rarely();
        let value = self.word(operation, site, &[a, b], kinds);
        self.release(a);
        self.release(b);
        self.store(result, value);
        self.builder.ins().jump(join, &[]);
        self.builder.switch_to_block(join);
        self.load(result)
    }
}
