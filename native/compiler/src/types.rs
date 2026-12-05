//! Which kinds of value each part of a program can have, worked out before any
//! code is written. A def is compiled once for each combination of argument kinds
//! it is called with. Where only one kind is possible, the code keeps the value in
//! a register without its tag and checks nothing.

use std::collections::HashMap;

use crate::input::{Expression, Line, Make, Program};

/// A set of kinds: bit n is the value tag n.
pub type Kinds = u8;

pub const NONE: Kinds = 1 << 0;
pub const BOOL: Kinds = 1 << 1;
pub const INT: Kinds = 1 << 2;
pub const FLOAT: Kinds = 1 << 3;
pub const TEXT: Kinds = 1 << 4;
pub const RANGE: Kinds = 1 << 5;
pub const LIST: Kinds = 1 << 6;
pub const TABLE: Kinds = 1 << 7;

/// The kinds whose values refer to an object that is counted.
pub const HEAP: Kinds = TEXT | LIST | TABLE;
/// What can be read from a list or table: anything a program can keep.
pub const ANY: Kinds = NONE | BOOL | INT | FLOAT | HEAP;

/// What a line of input can be: a number it reads as, or its text.
pub const ASKED: Kinds = INT | FLOAT | TEXT;

/// The kinds a library word gives (numbered as the runtime numbers them).
pub fn word(code: u64, arguments: &[Kinds]) -> Kinds {
    if arguments.contains(&0) {
        return 0; // it is never reached
    }
    match code {
        // numbers from, names of, words of, split by, a list written in the program
        10 | 25 | 27 | 31 | 36 => LIST,
        // count of, length of
        12 => INT,
        // first of, last of, #: of a text, a text
        13 | 14 | 19 if arguments[0] == TEXT => TEXT,
        13 | 14 | 19 | 23 => ANY,
        // largest of, smallest of, sum of
        15..=17 => INT | FLOAT,
        // joined with, upper and lower case, without, joining
        18 | 28 | 29 | 32 | 33 => TEXT,
        // contains, has, starts with, both, either, not
        20 | 24 | 30 | 39..=41 => BOOL,
        // rounded, and to a number of places
        42 => INT,
        43 => INT | FLOAT,
        // a new table, over
        21 | 26 => TABLE,
        // put, remove
        _ => NONE,
    }
}

/// The kinds of the items a `for each` goes through.
pub fn item(items: Kinds) -> Kinds {
    if items == RANGE {
        return INT;
    }
    let list = if items & LIST != 0 { ANY } else { 0 };
    let texts = if items & (TEXT | TABLE) != 0 { TEXT } else { 0 };
    list | texts
}

/// The one tag of a set that has one kind.
pub fn only(kinds: Kinds) -> Option<i64> {
    (kinds.count_ones() == 1).then(|| kinds.trailing_zeros() as i64)
}

/// The kinds an operation gives (numbered as the runtime numbers them).
pub fn operation(operation: u64, a: Kinds, b: Kinds) -> Kinds {
    if a == 0 || b == 0 {
        return 0; // it is never reached
    }
    match operation {
        // add, sub, mul: whole numbers stay whole; a whole float is taken as a
        // whole number first, so anything else can give either
        0..=2 if (a | b) & !(INT | BOOL) == 0 => INT,
        0..=3 => INT | FLOAT,
        4..=8 => BOOL,
        _ => RANGE,
    }
}

/// A def's value after another line: the line's value if it has one.
pub fn after(result: Kinds, line: Kinds) -> Kinds {
    if line & NONE == 0 {
        line
    } else {
        result | (line & !NONE)
    }
}

/// For each function, whether a call of it can leave its caller's line an answer:
/// its last line of level 0 can set one.
pub fn leaving(program: &Program) -> Vec<bool> {
    let mut leaves = vec![false; program.functions.len()];
    loop {
        let found: Vec<bool> = program.functions.iter().map(|function| function.lines.last().is_some_and(|line| sets(&line.code, &leaves))).collect();
        if found == leaves {
            return leaves;
        }
        leaves = found;
    }
}

/// Whether working `expression` out can set the running line's answer.
pub fn sets(expression: &Expression, leaves: &[bool]) -> bool {
    match expression {
        Expression::Question(_) | Expression::IsNot => true,
        Expression::Call(function, _, arguments) => leaves.get(*function) == Some(&true) || arguments.iter().any(|argument| sets(argument, leaves)),
        _ => expression.parts().into_iter().any(|part| sets(part, leaves)),
    }
}

/// One function compiled for one combination of argument kinds.
#[derive(Clone)]
pub struct Instance {
    pub function: usize,
    pub parameters: Vec<Kinds>,
    pub variables: Vec<Kinds>,
    pub result: Kinds,
}

pub struct Types {
    pub instances: Vec<Instance>,
    pub main: Vec<Kinds>, // the variables of the program's lines
    index: HashMap<(usize, Vec<Kinds>), usize>,
}

/// Combinations beyond this mean the program is not one to specialize like this.
const MOST: usize = 2000;

impl Types {
    pub fn instance(&self, function: usize, parameters: &[Kinds]) -> Option<usize> {
        self.index.get(&(function, parameters.to_vec())).copied()
    }

    /// Whether some def can call itself, directly or through others.
    pub fn recursive(&self, program: &Program) -> bool {
        fn calls(expression: &Expression, found: &mut Vec<usize>) {
            if let Expression::Call(function, ..) = expression {
                found.push(*function);
            }
            expression.parts().into_iter().for_each(|part| calls(part, found));
        }
        fn lines(body: &[Line], found: &mut Vec<usize>) {
            for line in body {
                calls(&line.code, found);
                if let Some((_, under)) = &line.under {
                    lines(under, found);
                }
            }
        }
        let graph: Vec<Vec<usize>> = program
            .functions
            .iter()
            .map(|function| {
                let mut found = Vec::new();
                lines(&function.lines, &mut found);
                found
            })
            .collect();
        // take away what calls nothing that is left: what stays is in a cycle
        let mut left: Vec<bool> = vec![true; graph.len()];
        loop {
            let done: Vec<usize> = (0..graph.len()).filter(|n| left[*n] && graph[*n].iter().all(|called| !left[*called])).collect();
            if done.is_empty() {
                return left.contains(&true);
            }
            done.into_iter().for_each(|n| left[n] = false);
        }
    }

    pub fn infer(program: &Program) -> Result<Types, String> {
        let mut types = Types { instances: Vec::new(), main: vec![0; program.main.variables], index: HashMap::new() };
        // kinds only grow, so going round until nothing does ends
        loop {
            let mut changed = false;
            let mut main = std::mem::take(&mut types.main);
            types.lines(program, &program.main.lines, &mut main, &mut changed)?;
            types.main = main;
            let mut number = 0;
            while number < types.instances.len() {
                let mut instance = types.instances[number].clone();
                let body = &program.functions[instance.function];
                let result = types.lines(program, &body.lines, &mut instance.variables, &mut changed)?;
                changed |= result | instance.result != types.instances[number].result;
                types.instances[number].result |= result;
                types.instances[number].variables = instance.variables;
                number += 1;
            }
            if !changed {
                return Ok(types);
            }
        }
    }

    fn lines(&mut self, program: &Program, lines: &[Line], variables: &mut [Kinds], changed: &mut bool) -> Result<Kinds, String> {
        let mut result = NONE;
        for line in lines {
            let kinds = self.expression(program, &line.code, variables, changed)?;
            result = after(result, kinds);
            if let Some((_, under)) = &line.under {
                // the lines under it may not run: what they give only may replace it
                result |= self.lines(program, under, variables, changed)? & !NONE;
            }
        }
        Ok(result)
    }

    fn set(variables: &mut [Kinds], number: usize, kinds: Kinds, changed: &mut bool) -> Result<(), String> {
        let variable = variables.get_mut(number).ok_or("no such variable")?;
        *changed |= *variable | kinds != *variable;
        *variable |= kinds;
        Ok(())
    }

    fn expression(&mut self, program: &Program, expression: &Expression, variables: &mut [Kinds], changed: &mut bool) -> Result<Kinds, String> {
        let mut of = |types: &mut Types, expression: &Expression, variables: &mut [Kinds]| types.expression(program, expression, variables, changed);
        Ok(match expression {
            Expression::None => NONE,
            Expression::Bool(_) => BOOL,
            Expression::Int(_) => INT,
            Expression::Float(_) => FLOAT,
            Expression::Text(_) => TEXT,
            Expression::Variable(number) | Expression::Maybe(number, _) => *variables.get(*number).ok_or("no such variable")?,
            Expression::Listed(number, _) => {
                Self::set(variables, *number, LIST, changed)?;
                variables[*number]
            }
            Expression::Say(value) | Expression::Question(value) => {
                of(self, value, variables)?;
                NONE
            }
            Expression::IsNot => NONE,
            Expression::Fail(_) => 0, // it gives nothing: nothing runs after it
            Expression::Set(number, value) => {
                let kinds = of(self, value, variables)?;
                Self::set(variables, *number, kinds, changed)?;
                NONE
            }
            Expression::Operate(which, _, a, b) => {
                let a = of(self, a, variables)?;
                let b = of(self, b, variables)?;
                operation(*which, a, b)
            }
            Expression::If(condition, then, otherwise) => {
                of(self, condition, variables)?;
                of(self, then, variables)? | of(self, otherwise, variables)?
            }
            Expression::Ask(number, _, _) => {
                Self::set(variables, *number, ASKED, changed)?;
                NONE
            }
            Expression::AskMany(number, them, ..) => {
                Self::set(variables, *number, LIST, changed)?;
                Self::set(variables, *them, LIST, changed)?;
                NONE
            }
            Expression::Word(code, _, arguments) => {
                let kinds = arguments.iter().map(|argument| of(self, argument, variables)).collect::<Result<Vec<_>, _>>()?;
                word(*code, &kinds)
            }
            Expression::Append(number, make, _, value) => {
                of(self, value, variables)?;
                if *make != Make::Never {
                    Self::set(variables, *number, LIST, changed)?;
                }
                NONE
            }
            Expression::Each(_, number, items, step) => {
                let items = of(self, items, variables)?;
                Self::set(variables, *number, item(items), changed)?;
                self.expression(program, step, variables, changed)?;
                NONE
            }
            Expression::Call(function, _, arguments) => {
                let parameters = arguments.iter().map(|argument| of(self, argument, variables)).collect::<Result<Vec<_>, _>>()?;
                let key = (*function, parameters);
                let number = match self.index.get(&key) {
                    Some(number) => *number,
                    None => {
                        let body = program.functions.get(key.0).ok_or("no such function")?;
                        if key.1.len() != body.parameters || self.instances.len() == MOST {
                            return Err("the calls do not fit their functions, or take too many kinds of values".into());
                        }
                        let mut kinds = key.1.clone();
                        kinds.resize(body.variables, 0);
                        self.instances.push(Instance { function: key.0, parameters: key.1.clone(), variables: kinds, result: 0 });
                        self.index.insert(key, self.instances.len() - 1);
                        *changed = true;
                        self.instances.len() - 1
                    }
                };
                // a variable given to a def that sets that argument gets what it leaves
                let body = &program.functions[*function];
                for (position, argument) in arguments.iter().enumerate() {
                    if let (true, Some(variable)) = (body.writes[position], argument.variable()) {
                        let kinds = self.instances[number].variables[position];
                        Self::set(variables, variable, kinds, changed)?;
                    }
                }
                self.instances[number].result
            }
        })
    }
}
