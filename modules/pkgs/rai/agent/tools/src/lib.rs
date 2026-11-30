use serde::{Deserialize, Serialize};

pub const ABORTED: &str = "aborted";
pub const TIMEOUT_PREFIX: &str = "timeout";

#[derive(Serialize, Deserialize)]
pub struct Request {
    pub command: String,
    pub timeout: Option<f64>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Message {
    Stdout { data: String },
    Stderr { data: String },
    Exit { code: i32 },
    Error { message: String },
}
