//! The words a library writes in C (`ccode`), for the back end that writes C: what each
//! version says it is given and gives.

use crate::types::{Kinds, ANY, BOOL, FLOAT, INT, LIST, TABLE, TEXT};

#[derive(Clone, Copy, PartialEq)]
pub enum Type {
    Value,
    Int,
    Bool,
    Float,
    Text,
    List,
    Table,
    Same, // `T`: the same kind wherever it is written
    ListOfInt,
    ListOfText,
    ListOfSame,
    TableOfSame,
    NewList, // given back: one that holds nothing yet
    NewTable,
    Nothing,
    Fails, // the word stops the program
}

impl Type {
    pub fn read(word: &str) -> Result<Type, String> {
        Ok(match word {
            "value" => Type::Value,
            "int" => Type::Int,
            "bool" => Type::Bool,
            "float" => Type::Float,
            "text" => Type::Text,
            "list" => Type::List,
            "table" => Type::Table,
            "T" => Type::Same,
            "list-of-int" => Type::ListOfInt,
            "list-of-text" => Type::ListOfText,
            "list-of-T" => Type::ListOfSame,
            "table-of-T" => Type::TableOfSame,
            "new-list" => Type::NewList,
            "new-table" => Type::NewTable,
            "nothing" => Type::Nothing,
            "fails" => Type::Fails,
            other => return Err(format!("a C body cannot say {other}")),
        })
    }

    /// The kinds of value it is: what an argument of this type can be.
    pub fn kinds(self) -> Kinds {
        match self {
            Type::Value | Type::Same => ANY,
            Type::Int => INT,
            Type::Bool => BOOL,
            Type::Float => FLOAT,
            Type::Text => TEXT,
            Type::List | Type::ListOfInt | Type::ListOfText | Type::ListOfSame | Type::NewList => LIST,
            Type::Table | Type::TableOfSame | Type::NewTable => TABLE,
            Type::Nothing | Type::Fails => 0,
        }
    }
}

pub struct Version {
    pub taken: Vec<Type>,
    pub gives: Type,
    pub or_nothing: bool,
    pub code: String,
}

impl Version {
    /// Whether its C lines say where an error happened.
    pub fn needs_place(&self) -> bool {
        self.code.split(|c: char| !c.is_alphanumeric() && c != '_').any(|word| word == "where" || word == "dl_fail")
    }

    /// The kinds it can take as argument `n`, a list of which holds `items`.
    pub fn takes(&self, n: usize, items: Kinds) -> Kinds {
        match self.taken[n] {
            // only where the analysis knows what the list holds
            Type::ListOfInt if items & !INT != 0 => 0,
            Type::ListOfText if items & !TEXT != 0 => 0,
            kind => kind.kinds(),
        }
    }
}

pub struct Word {
    pub name: String, // its phrase
    pub versions: Vec<Version>,
}

impl Word {
    /// The versions that arguments of these kinds can get, in the order they are
    /// tried, each with whether it takes whatever is left.
    pub fn chosen(&self, given: &[Kinds], items: &[Kinds]) -> Vec<(usize, bool)> {
        let mut found = Vec::new();
        for (number, version) in self.versions.iter().enumerate() {
            let takes: Vec<Kinds> = (0..given.len()).map(|n| version.takes(n, items[n])).collect();
            if given.iter().zip(&takes).all(|(kinds, takes)| kinds & takes != 0) {
                let certain = given.iter().zip(&takes).all(|(kinds, takes)| kinds & !takes == 0);
                found.push((number, certain));
                if certain {
                    break;
                }
            }
        }
        found
    }
}
