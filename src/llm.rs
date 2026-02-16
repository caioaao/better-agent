use genai::chat::ChatRequest;

pub struct Response {
    pub source_code: String,
}

pub struct GenAIClient {
    client: genai::Client,
    model: String,
}

impl GenAIClient {
    pub async fn call(&mut self, request: ChatRequest) -> anyhow::Result<Response> {
        let response = self
            .client
            .exec_chat(&self.model, request.clone(), None)
            .await?
            .first_text()
            .unwrap_or("NO ANSWER")
            .to_string();

        Ok(Response {
            source_code: response,
        })
    }
}
