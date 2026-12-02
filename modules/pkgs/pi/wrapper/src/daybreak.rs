use std::fmt;

use clap::ValueEnum;
use serde::Deserialize;

pub const EXTENSION: &str = "daybreak.ts";

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Daybreak {
    Blue,
    Red,
}

impl Daybreak {
    pub fn as_str(self) -> &'static str {
        match self {
            Daybreak::Blue => "blue",
            Daybreak::Red => "red",
        }
    }
}

impl fmt::Display for Daybreak {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
