use crate::chat;

#[derive(Clone, Debug)]
pub struct Response {
    pub answer: Vec<chat::MessageContent>,
}
