//! Type for all chat APIs

use std::fmt;

#[derive(Debug, Clone)]
pub enum MessageContent {
    Text(String),
    // TODO: support binary type
}

impl fmt::Display for MessageContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MessageContent::Text(text) => write!(f, "{}", text),
        }
    }
}
