//! Type for all chat APIs

#[derive(Debug, Clone)]
pub enum MessageContent {
    Text(String),
    // TODO: support binary type
}
