//! Which kinds of value each part of a program can have, worked out before any
//! code is written. A def is compiled once for each combination of argument kinds
//! it is called with. Where only one kind is possible, the code keeps the value in
//! a register without its tag and checks nothing.

use std::collections::HashMap;
use std::ptr;

use crate::input::{Expression, Line, Make, Program};
use crate::library::{Type, Word};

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

/// For the C translator only: an operation gives a float only if a float or a text,
/// which may read as one, can go into it. Nothing, a list or a table never does:
/// the operation stops there.
fn operation_of_numbers(which: u64, a: Kinds, b: Kinds) -> Kinds {
    match operation(which, a, b) {
        kinds if which <= 2 && kinds != 0 && (a | b) & (FLOAT | TEXT) == 0 => INT,
        kinds => kinds,
    }
}

/// What the lists and tables that can reach one another hold, for the C translator.
/// Places a container can pass between share one of these, so what is added through
/// one name is known under every other.
struct Holding {
    parent: usize, // itself, or the one this has become part of
    items: Kinds,  // a list's items, or a table's values
    inner: Option<usize>, // the holding of those, when they are lists or tables
}

/// The code a variable or an expression belongs to: an instance, or the program.
pub const PROGRAM: usize = usize::MAX;

/// An expression as one instance runs it.
type At = (usize, *const Expression);

/// One function compiled for one combination of argument kinds.
#[derive(Clone)]
pub struct Instance {
    pub function: usize,
    pub parameters: Vec<Kinds>,
    pub variables: Vec<Kinds>,
    pub result: Kinds,
}

/// More combinations of argument kinds than this stay one general def.
const SPLIT: u32 = 16;

/// The combinations of single kinds `parameters` can be, or themselves when there
/// are too many.
pub fn combinations(parameters: &[Kinds]) -> Vec<Vec<Kinds>> {
    if parameters.iter().try_fold(1u32, |all, kinds| all.checked_mul(kinds.count_ones()).filter(|all| *all <= SPLIT && *all > 0)).is_none() {
        return vec![parameters.to_vec()];
    }
    parameters.iter().fold(vec![Vec::new()], |found, kinds| {
        found.iter().flat_map(|first| (0..8).filter(|bit| kinds & (1 << bit) != 0).map(move |bit| [first.as_slice(), &[1 << bit]].concat())).collect()
    })
}

pub struct Types {
    split: bool, // the analysis the C translator uses, which also follows containers
    holdings: Vec<Holding>,
    main_holdings: Vec<usize>,
    unknown: Option<usize>, // the holding of what could hold anything
    defs: Vec<(Vec<usize>, usize)>, // for each instance, the holdings of its variables and of its result
    places: HashMap<At, usize>,
    found: HashMap<At, Kinds>,
    owner: usize,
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
        Types::inferred(program, false)
    }

    pub fn inferred(program: &Program, split: bool) -> Result<Types, String> {
        let mut types = Types {
            split,
            holdings: Vec::new(),
            main_holdings: Vec::new(),
            unknown: None,
            defs: Vec::new(),
            places: HashMap::new(),
            found: HashMap::new(),
            owner: PROGRAM,
            instances: Vec::new(),
            main: vec![0; program.main.variables],
            index: HashMap::new(),
        };
        types.main_holdings = (0..program.main.variables).map(|_| types.holding()).collect();
        // kinds only grow, so going round until nothing does ends
        loop {
            let mut changed = false;
            let mut main = std::mem::take(&mut types.main);
            types.owner = PROGRAM;
            types.lines(program, &program.main.lines, &mut main, &mut changed)?;
            types.main = main;
            let mut number = 0;
            while number < types.instances.len() {
                let mut instance = types.instances[number].clone();
                let body = &program.functions[instance.function];
                types.owner = number;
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
            if self.split && self.owner != PROGRAM {
                // any line may be the one whose value the def gives
                let (value, given) = (self.place(&line.code), self.defs[self.owner].1);
                self.join(value, given, changed);
            }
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

    // ---- what containers hold (the C translator)

    fn holding(&mut self) -> usize {
        let number = self.holdings.len();
        self.holdings.push(Holding { parent: number, items: 0, inner: None });
        number
    }

    fn root(&self, mut holding: usize) -> usize {
        while self.holdings[holding].parent != holding {
            holding = self.holdings[holding].parent;
        }
        holding
    }

    /// The two are the same from now on.
    fn join(&mut self, a: usize, b: usize, changed: &mut bool) {
        let (a, b) = (self.root(a), self.root(b));
        if a == b {
            return;
        }
        *changed = true;
        self.holdings[b].parent = a;
        self.holdings[a].items |= self.holdings[b].items;
        match (self.holdings[a].inner, self.holdings[b].inner) {
            (Some(x), Some(y)) => self.join(x, y, changed),
            (None, inner) => self.holdings[a].inner = inner,
            _ => {}
        }
    }

    /// The holding of the items of `holding`.
    fn inner(&mut self, holding: usize) -> usize {
        let holding = self.root(holding);
        match self.holdings[holding].inner {
            Some(inner) => inner,
            None => {
                let inner = self.holding();
                self.holdings[holding].inner = Some(inner);
                inner
            }
        }
    }

    fn holds(&mut self, holding: usize, kinds: Kinds, changed: &mut bool) {
        let holding = self.root(holding);
        *changed |= self.holdings[holding].items | kinds != self.holdings[holding].items;
        self.holdings[holding].items |= kinds;
    }

    fn items(&self, holding: usize) -> Kinds {
        self.holdings[self.root(holding)].items
    }

    fn variable_holding(&self, number: usize) -> usize {
        match self.owner {
            PROGRAM => self.main_holdings[number],
            owner => self.defs[owner].0[number],
        }
    }

    /// The holding of an expression's value, in the code being gone through.
    fn place(&mut self, expression: &Expression) -> usize {
        if let Some(number) = expression.variable() {
            return self.variable_holding(number);
        }
        let key = (self.owner, ptr::from_ref(expression));
        match self.places.get(&key) {
            Some(holding) => *holding,
            None => {
                let holding = self.holding();
                self.places.insert(key, holding);
                holding
            }
        }
    }

    /// The kinds found for an expression of `owner`; 0 if it is never reached.
    pub fn kinds(&self, owner: usize, expression: &Expression) -> Kinds {
        self.found.get(&(owner, ptr::from_ref(expression))).copied().unwrap_or(0)
    }

    /// What the list or table an expression of `owner` gives can hold.
    pub fn held(&self, owner: usize, expression: &Expression) -> Kinds {
        let holding = match expression.variable() {
            Some(number) if owner == PROGRAM => Some(self.main_holdings[number]),
            Some(number) => Some(self.defs[owner].0[number]),
            None => self.places.get(&(owner, ptr::from_ref(expression))).copied(),
        };
        holding.map_or(0, |holding| self.items(holding))
    }

    fn given(&self, arguments: &[Expression]) -> Vec<Kinds> {
        arguments.iter().map(|argument| self.found.get(&(self.owner, ptr::from_ref(argument))).copied().unwrap_or(0)).collect()
    }

    /// A holding of anything, for what comes out of a word that does not say.
    fn anything(&mut self) -> usize {
        if let Some(holding) = self.unknown {
            return holding;
        }
        let holding = self.holding();
        self.holdings[holding].items = ANY;
        self.holdings[holding].inner = Some(holding);
        self.unknown = Some(holding);
        holding
    }

    /// What a library's C word gives, and what it does with lists and tables, as its
    /// versions say it. A word changes them only where it names `T`.
    fn library(&mut self, word: &Word, expression: &Expression, arguments: &[Expression], changed: &mut bool) -> Kinds {
        let given = self.given(arguments);
        if given.contains(&0) {
            return 0; // it is never reached
        }
        let places: Vec<usize> = arguments.iter().map(|argument| self.place(argument)).collect();
        let items: Vec<Kinds> = places.iter().map(|place| self.items(*place)).collect();
        let value = self.place(expression);
        let mut result = 0;
        for (number, _) in word.chosen(&given, &items) {
            let version = &word.versions[number];
            if version.gives == Type::Fails {
                continue;
            }
            let of = |types: &[Type]| (0..arguments.len()).filter(|n| types.contains(&version.taken[*n])).collect::<Vec<_>>();
            let (bare, containers) = (of(&[Type::Same]), of(&[Type::ListOfSame, Type::TableOfSame]));
            let mut same = bare.iter().fold(0, |all, n| all | given[*n]);
            same |= containers.iter().fold(0, |all, n| all | self.items(places[*n]));
            // a `T` given beside a list or table of `T` may be put into it
            for container in &containers {
                for n in &bare {
                    self.holds(places[*container], given[*n], changed);
                    let inner = self.inner(places[*container]);
                    self.join(inner, places[*n], changed);
                }
                self.holds(places[containers[0]], self.items(places[*container]), changed);
                self.holds(places[*container], self.items(places[containers[0]]), changed);
                let (first, other) = (self.inner(places[containers[0]]), self.inner(places[*container]));
                self.join(first, other, changed);
            }
            let sources: Vec<usize> = containers.iter().map(|n| self.inner(places[*n])).chain(bare.iter().map(|n| places[*n])).collect();
            result |= match version.gives {
                Type::Same => {
                    for source in sources {
                        self.join(value, source, changed);
                    }
                    same
                }
                Type::ListOfSame | Type::TableOfSame => {
                    self.holds(value, same, changed);
                    for source in sources {
                        let inner = self.inner(value);
                        self.join(inner, source, changed);
                    }
                    version.gives.kinds()
                }
                Type::ListOfText => {
                    self.holds(value, TEXT, changed);
                    LIST
                }
                Type::ListOfInt => {
                    self.holds(value, INT, changed);
                    LIST
                }
                // it does not say what it holds, and may be an argument
                Type::Value | Type::List | Type::Table => {
                    let anything = self.anything();
                    self.join(value, anything, changed);
                    for n in of(&[Type::Value, Type::List, Type::Table]) {
                        self.join(value, places[n], changed);
                    }
                    version.gives.kinds()
                }
                Type::Nothing => NONE,
                kind => kind.kinds(),
            };
            if version.or_nothing {
                result |= NONE;
            }
        }
        result
    }

    /// Follows what an expression does with lists and tables, and narrows the kinds
    /// it gives by what they hold. Only what the translator translates is followed.
    fn follow(&mut self, program: &Program, expression: &Expression, mut kinds: Kinds, changed: &mut bool) -> Kinds {
        match expression {
            Expression::If(_, then, otherwise) => {
                let value = self.place(expression);
                for part in [then, otherwise] {
                    let part = self.place(part);
                    self.join(value, part, changed);
                }
            }
            Expression::Set(number, value) => {
                // `is` keeps a copy; sharing the holding only says more than needed
                let (variable, value) = (self.variable_holding(*number), self.place(value));
                self.join(variable, value, changed);
            }
            Expression::Append(number, _, _, value) => {
                let list = self.variable_holding(*number);
                let item = self.found.get(&(self.owner, ptr::from_ref(&**value))).copied().unwrap_or(0);
                self.holds(list, item, changed);
                let (inner, value) = (self.inner(list), self.place(value));
                self.join(inner, value, changed);
            }
            Expression::Word(code, _, arguments) if kinds != 0 => {
                let given = self.given(arguments);
                let value = self.place(expression);
                match code {
                    // numbers from
                    10 => self.holds(value, INT, changed),
                    // a list written in the program
                    36 => {
                        for (argument, item) in arguments.iter().zip(&given) {
                            self.holds(value, *item, changed);
                            let (inner, argument) = (self.inner(value), self.place(argument));
                            self.join(inner, argument, changed);
                        }
                    }
                    _ => {}
                }
            }
            Expression::Library(number, _, arguments) => {
                kinds = self.library(&program.words[*number], expression, arguments, changed);
            }
            _ => {}
        }
        kinds
    }

    fn expression(&mut self, program: &Program, expression: &Expression, variables: &mut [Kinds], changed: &mut bool) -> Result<Kinds, String> {
        let mut kinds = self.plain(program, expression, variables, changed)?;
        if self.split {
            kinds = self.follow(program, expression, kinds, changed);
            // kinds only grow, so the last round leaves what the translator reads
            *self.found.entry((self.owner, ptr::from_ref(expression))).or_insert(0) |= kinds;
        }
        Ok(kinds)
    }

    /// The kinds an expression gives, going through its parts.
    fn plain(&mut self, program: &Program, expression: &Expression, variables: &mut [Kinds], changed: &mut bool) -> Result<Kinds, String> {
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
                if self.split { operation_of_numbers(*which, a, b) } else { operation(*which, a, b) }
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
            // only the C translator has these: what they give is worked out in `follow`
            Expression::Library(_, _, arguments) => {
                for argument in arguments {
                    of(self, argument, variables)?;
                }
                if !self.split {
                    return Err("words written in C are for the back end that writes C".into());
                }
                0
            }
            Expression::Append(number, make, _, value) => {
                of(self, value, variables)?;
                if *make != Make::Never {
                    Self::set(variables, *number, LIST, changed)?;
                }
                NONE
            }
            Expression::Each(_, number, source, step) => {
                let items = of(self, source, variables)?;
                let gone_through = if self.split && items != RANGE {
                    // a list gives what it holds; a table its names and a text its letters
                    let mut found = if items & (TEXT | TABLE) != 0 { TEXT } else { 0 };
                    if items & LIST != 0 {
                        let list = self.place(source);
                        found |= self.items(list);
                        let (inner, variable) = (self.inner(list), self.variable_holding(*number));
                        self.join(inner, variable, changed);
                    }
                    found
                } else {
                    item(items)
                };
                Self::set(variables, *number, gone_through, changed)?;
                self.expression(program, step, variables, changed)?;
                NONE
            }
            Expression::Call(function, _, arguments) => {
                let parameters = arguments.iter().map(|argument| of(self, argument, variables)).collect::<Result<Vec<_>, _>>()?;
                let wanted = match self.split {
                    // no value reaches an argument yet
                    true if parameters.contains(&0) => Vec::new(),
                    true => combinations(&parameters),
                    false => vec![parameters],
                };
                let mut result = 0;
                for parameters in wanted {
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
                            let holdings = (0..body.variables).map(|_| self.holding()).collect();
                            let given = self.holding();
                            self.defs.push((holdings, given));
                            self.instances.push(Instance { function: key.0, parameters: key.1.clone(), variables: kinds, result: 0 });
                            self.index.insert(key, self.instances.len() - 1);
                            *changed = true;
                            self.instances.len() - 1
                        }
                    };
                    result |= self.instances[number].result;
                    if self.split {
                        for (position, argument) in arguments.iter().enumerate() {
                            let (parameter, argument) = (self.defs[number].0[position], self.place(argument));
                            self.join(parameter, argument, changed);
                        }
                        let (value, given) = (self.place(expression), self.defs[number].1);
                        self.join(value, given, changed);
                    }
                    // a variable given to a def that sets that argument gets what it leaves
                    let body = &program.functions[*function];
                    for (position, argument) in arguments.iter().enumerate() {
                        if let (true, Some(variable)) = (body.writes[position], argument.variable()) {
                            let kinds = self.instances[number].variables[position];
                            Self::set(variables, variable, kinds, changed)?;
                        }
                    }
                }
                result
            }
        })
    }
}
