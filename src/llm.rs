use genai::chat::ChatRequest;
use tracing::{debug, instrument};

pub struct Response {
    pub source_code: String,
}

pub struct GenAIClient {
    client: genai::Client,
    model: String,
}

impl GenAIClient {
    pub fn new(model: impl Into<String>) -> anyhow::Result<Self> {
        Ok(Self {
            client: genai::Client::default(),
            model: model.into(),
        })
    }

    #[instrument(skip(self, request), fields(model = %self.model, response_len))]
    pub async fn call(&mut self, request: ChatRequest) -> anyhow::Result<Response> {
        debug!("Sending LLM request");

        let response = self
            .client
            .exec_chat(&self.model, request.clone(), None)
            .await?
            .first_text()
            .unwrap_or("NO ANSWER")
            .to_string();

        tracing::Span::current().record("response_len", response.len());
        debug!(response_len = response.len(), "Received LLM response");

        Ok(Response {
            source_code: response,
        })
    }
}
