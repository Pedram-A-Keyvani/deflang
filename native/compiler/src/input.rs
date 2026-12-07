//! The form the frontend writes (README.md).

use std::iter::Peekable;

use crate::library::{Type, Version, Word};

#[derive(Clone, Copy, PartialEq)]
pub enum Make {
    Never,
    Always,
    IfUnset,
}

pub enum Expression {
    None,
    Bool(bool),
    Int(i64),
    Float(i64), // its bits
    Text(u64),
    Word(u64, u64, Vec<Expression>), // a library word's number, site, arguments
    Append(usize, Make, u64, Box<Expression>), // list variable, when to make it, site, item
    Variable(usize),
    Maybe(usize, u64),  // a variable no line may have set, the error when none has
    Listed(usize, u64), // a variable that is an empty list when no line has set it, site
    Fail(u64),          // the program stops with the message the site has
    Ask(usize, u64, u64),                 // variable, site, the name asked for
    AskMany(usize, usize, u64, i64, u64), // variable, `them`, site, how many, the name
    Operate(u64, u64, Box<Expression>, Box<Expression>), // operation, site
    Say(Box<Expression>),
    Question(Box<Expression>), // sets the line's answer to its truth
    IsNot,                     // sets the line's answer to the opposite of the one it reads
    Set(usize, Box<Expression>),
    Each(u64, usize, Box<Expression>, Box<Expression>), // site, variable, items, step
    If(Box<Expression>, Box<Expression>, Box<Expression>), // condition, then, otherwise
    Call(usize, u64, Vec<Expression>), // function, site
    Library(usize, u64, Vec<Expression>), // a word a library writes in C, site
}

impl Expression {
    /// The variable it is written as, if it is one.
    pub fn variable(&self) -> Option<usize> {
        match self {
            Expression::Variable(number) | Expression::Maybe(number, _) => Some(*number),
            _ => None,
        }
    }

    /// The variable it needs to know whether a line has set.
    pub fn asks_whether_set(&self) -> Option<usize> {
        match self {
            Expression::Maybe(number, _) | Expression::Listed(number, _) | Expression::Append(number, Make::IfUnset, _, _) => Some(*number),
            _ => None,
        }
    }

    /// The expressions it is made of.
    pub fn parts(&self) -> Vec<&Expression> {
        match self {
            Expression::None | Expression::Bool(_) | Expression::Int(_) | Expression::Float(_) | Expression::Text(_) | Expression::Variable(_) => Vec::new(),
            Expression::Maybe(..) | Expression::Listed(..) | Expression::Fail(_) => Vec::new(),
            Expression::Ask(..) | Expression::AskMany(..) | Expression::IsNot => Vec::new(),
            Expression::Say(a) | Expression::Question(a) | Expression::Set(_, a) | Expression::Append(_, _, _, a) => vec![a],
            Expression::Operate(_, _, a, b) | Expression::Each(_, _, a, b) => vec![a, b],
            Expression::If(a, b, c) => vec![a, b, c],
            Expression::Word(_, _, arguments) | Expression::Call(_, _, arguments) | Expression::Library(_, _, arguments) => arguments.iter().collect(),
        }
    }
}

pub struct Function {
    pub parameters: usize,
    /// For each parameter, whether the def sets it: then the caller's variable is set.
    pub writes: Vec<bool>,
    pub variables: usize,
    pub lines: Vec<Line>,
}

pub struct Line {
    pub code: Expression,
    /// The lines indented under it, and the error when it leaves no answer.
    pub under: Option<(u64, Vec<Line>)>,
}

pub struct Program<'a> {
    /// The texts, sites and Python's tables, which the runtime reads when the program
    /// starts, and how many texts there are.
    pub tables: &'a str,
    pub texts: usize,
    pub functions: Vec<Function>,
    pub main: Function,
    pub words: Vec<Word>,
}

struct Words<'a>(Peekable<std::str::SplitAsciiWhitespace<'a>>);

impl<'a> Words<'a> {
    fn next(&mut self) -> Result<&'a str, String> {
        self.0.next().ok_or_else(|| "the program ends early".into())
    }

    fn number<T: std::str::FromStr>(&mut self) -> Result<T, String> {
        let word = self.next()?;
        word.parse().map_err(|_| format!("not a number: {word}"))
    }

    fn expression(&mut self) -> Result<Expression, String> {
        let kind = self.next()?;
        // the operations, numbered as the runtime numbers them
        const OPERATIONS: [&str; 10] = ["add", "sub", "mul", "div", "lt", "gt", "le", "ge", "eq", "range"];
        if let Some(operation) = OPERATIONS.iter().position(|name| *name == kind) {
            let site = self.number()?;
            return Ok(Expression::Operate(operation as u64, site, self.boxed()?, self.boxed()?));
        }
        Ok(match kind {
            "none" => Expression::None,
            "bool" => Expression::Bool(self.number::<u8>()? != 0),
            "int" => Expression::Int(self.number()?),
            "float" => Expression::Float(self.number()?),
            "text" => Expression::Text(self.number()?),
            "var" => Expression::Variable(self.number()?),
            "maybe" => Expression::Maybe(self.number()?, self.number()?),
            "listed" => Expression::Listed(self.number()?, self.number()?),
            "fail" => Expression::Fail(self.number()?),
            "ask" => Expression::Ask(self.number()?, self.number()?, self.number()?),
            "askmany" => Expression::AskMany(self.number()?, self.number()?, self.number()?, self.number()?, self.number()?),
            "word" => {
                let (code, site, count) = (self.number()?, self.number()?, self.number::<usize>()?);
                let arguments = (0..count).map(|_| self.expression()).collect::<Result<_, _>>()?;
                Expression::Word(code, site, arguments)
            }
            "append" => {
                let variable = self.number()?;
                let make = match self.number::<u8>()? {
                    0 => Make::Never,
                    1 => Make::Always,
                    _ => Make::IfUnset,
                };
                Expression::Append(variable, make, self.number()?, self.boxed()?)
            }
            "say" => Expression::Say(self.boxed()?),
            "question" => Expression::Question(self.boxed()?),
            "isnot" => Expression::IsNot,
            "set" => Expression::Set(self.number()?, self.boxed()?),
            "each" => Expression::Each(self.number()?, self.number()?, self.boxed()?, self.boxed()?),
            "if" => Expression::If(self.boxed()?, self.boxed()?, self.boxed()?),
            "call" => {
                let (function, site, count) = (self.number()?, self.number()?, self.number::<usize>()?);
                let arguments = (0..count).map(|_| self.expression()).collect::<Result<_, _>>()?;
                Expression::Call(function, site, arguments)
            }
            "library" => {
                let (word, site, count) = (self.number()?, self.number()?, self.number::<usize>()?);
                let arguments = (0..count).map(|_| self.expression()).collect::<Result<_, _>>()?;
                Expression::Library(word, site, arguments)
            }
            other => return Err(format!("unknown expression: {other}")),
        })
    }

    fn text(&mut self) -> Result<String, String> {
        let word = self.next()?;
        let digits = word.strip_prefix('x').ok_or_else(|| format!("not a text: {word}"))?.as_bytes();
        let bytes = digits.chunks(2).map(|pair| std::str::from_utf8(pair).ok().and_then(|pair| u8::from_str_radix(pair, 16).ok()).ok_or_else(|| format!("not a text: {word}"))).collect::<Result<Vec<u8>, _>>()?;
        String::from_utf8(bytes).map_err(|error| error.to_string())
    }

    fn word(&mut self) -> Result<Word, String> {
        let name = self.text()?;
        let versions = (0..self.number::<usize>()?)
            .map(|_| {
                let taken = (0..self.number::<usize>()?).map(|_| Type::read(self.next()?)).collect::<Result<_, _>>()?;
                let gives = Type::read(self.next()?)?;
                let or_nothing = self.number::<u8>()? != 0;
                Ok(Version { taken, gives, or_nothing, code: self.text()? })
            })
            .collect::<Result<_, String>>()?;
        Ok(Word { name, versions })
    }

    fn boxed(&mut self) -> Result<Box<Expression>, String> {
        self.expression().map(Box::new)
    }

    fn function(&mut self) -> Result<Function, String> {
        let parameters: usize = self.number()?;
        let writes = (0..parameters).map(|_| Ok(self.number::<u8>()? != 0)).collect::<Result<_, String>>()?;
        let (variables, count) = (self.number()?, self.number::<usize>()?);
        let lines = self.lines(count)?;
        Ok(Function { parameters, writes, variables, lines })
    }

    fn lines(&mut self, count: usize) -> Result<Vec<Line>, String> {
        (0..count).map(|_| self.line()).collect()
    }

    fn line(&mut self) -> Result<Line, String> {
        let code = self.expression()?;
        let under = if self.0.next_if_eq(&"under").is_some() {
            let (message, count) = (self.number()?, self.number()?);
            Some((message, self.lines(count)?))
        } else {
            None
        };
        Ok(Line { code, under })
    }
}

pub fn read(source: &str) -> Result<Program<'_>, String> {
    let start = source.find("\nfunctions\n").ok_or("the program has no functions")?;
    let mut words = Words(source[start..].split_ascii_whitespace().peekable());
    words.next()?;
    let count: usize = words.number()?;
    let functions = (0..count).map(|_| words.function()).collect::<Result<_, _>>()?;
    let main = words.function()?;
    let mut head = source[..start].split_ascii_whitespace().skip_while(|word| *word != "texts").skip(1);
    let texts = head.next().and_then(|count| count.parse().ok()).ok_or("the program has no texts")?;
    let mut library = Vec::new();
    if let Some(at) = source[..start].find("\ncwords\n") {
        let mut words = Words(source[at..start].split_ascii_whitespace().peekable());
        words.next()?;
        library = (0..words.number::<usize>()?).map(|_| words.word()).collect::<Result<_, _>>()?;
    }
    Ok(Program { tables: &source[..start], texts, functions, main, words: library })
}
