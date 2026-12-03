//! The form the frontend writes (README.md).

pub enum Expression {
    None,
    Bool(bool),
    Int(i64),
    Float(i64), // its bits
    Text(u64),
    Word(u64, u64, Vec<Expression>), // a library word's number, site, arguments
    Append(usize, bool, u64, Box<Expression>), // list variable, whether to make it, site, item
    Variable(usize),
    Ask(usize, u64, u64),                 // variable, site, the name asked for
    AskMany(usize, usize, u64, i64, u64), // variable, `them`, site, how many, the name
    Operate(u64, u64, Box<Expression>, Box<Expression>), // operation, site
    Say(Box<Expression>),
    Set(usize, Box<Expression>),
    Each(u64, usize, Box<Expression>, Box<Expression>), // site, variable, items, step
    If(Box<Expression>, Box<Expression>, Box<Expression>), // condition, then, otherwise
    Call(usize, u64, Vec<Expression>), // function, site
}

pub struct Function {
    pub parameters: usize,
    /// For each parameter, whether the def sets it: then the caller's variable is set.
    pub writes: Vec<bool>,
    pub variables: usize,
    pub lines: Vec<Expression>,
}

pub struct Program<'a> {
    /// The texts, sites and Python's tables, which the runtime reads when the program
    /// starts, and how many texts there are.
    pub tables: &'a str,
    pub texts: usize,
    pub functions: Vec<Function>,
    pub main: Function,
}

struct Words<'a>(std::str::SplitAsciiWhitespace<'a>);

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
            "ask" => Expression::Ask(self.number()?, self.number()?, self.number()?),
            "askmany" => Expression::AskMany(self.number()?, self.number()?, self.number()?, self.number()?, self.number()?),
            "word" => {
                let (code, site, count) = (self.number()?, self.number()?, self.number::<usize>()?);
                let arguments = (0..count).map(|_| self.expression()).collect::<Result<_, _>>()?;
                Expression::Word(code, site, arguments)
            }
            "append" => Expression::Append(self.number()?, self.number::<u8>()? != 0, self.number()?, self.boxed()?),
            "say" => Expression::Say(self.boxed()?),
            "set" => Expression::Set(self.number()?, self.boxed()?),
            "each" => Expression::Each(self.number()?, self.number()?, self.boxed()?, self.boxed()?),
            "if" => Expression::If(self.boxed()?, self.boxed()?, self.boxed()?),
            "call" => {
                let (function, site, count) = (self.number()?, self.number()?, self.number::<usize>()?);
                let arguments = (0..count).map(|_| self.expression()).collect::<Result<_, _>>()?;
                Expression::Call(function, site, arguments)
            }
            other => return Err(format!("unknown expression: {other}")),
        })
    }

    fn boxed(&mut self) -> Result<Box<Expression>, String> {
        self.expression().map(Box::new)
    }

    fn function(&mut self) -> Result<Function, String> {
        let parameters: usize = self.number()?;
        let writes = (0..parameters).map(|_| Ok(self.number::<u8>()? != 0)).collect::<Result<_, String>>()?;
        let (variables, count) = (self.number()?, self.number::<usize>()?);
        let lines = (0..count).map(|_| self.expression()).collect::<Result<_, _>>()?;
        Ok(Function { parameters, writes, variables, lines })
    }
}

pub fn read(source: &str) -> Result<Program<'_>, String> {
    let start = source.find("\nfunctions\n").ok_or("the program has no functions")?;
    let mut words = Words(source[start..].split_ascii_whitespace());
    words.next()?;
    let count: usize = words.number()?;
    let functions = (0..count).map(|_| words.function()).collect::<Result<_, _>>()?;
    let main = words.function()?;
    let mut head = source[..start].split_ascii_whitespace().skip_while(|word| *word != "texts").skip(1);
    let texts = head.next().and_then(|count| count.parse().ok()).ok_or("the program has no texts")?;
    Ok(Program { tables: &source[..start], texts, functions, main })
}
