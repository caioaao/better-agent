use crate::llm::GenAIClient;
use crate::lua::LuaRepl;
use crate::repl;
use crate::response::Response;

pub struct Agent {
    repl: LuaRepl,
    llm: GenAIClient,
}

impl Agent {
    pub fn new(repl: LuaRepl, llm: GenAIClient) -> Self {
        Self { repl, llm }
    }

    pub async fn call(self: &mut Self, query: &str) -> anyhow::Result<Response> {
        let mut response = None;
        while response.is_none() {
            let repl_history = repl::format_history(&self.repl.history);
            let prompt = build_prompt(query, &repl_history);
            let llm_response = self.llm.call(prompt).await?;
            response = self.repl.eval(&llm_response.source_code).await?
        }

        response.ok_or_else(|| anyhow::anyhow!("Empty response"))
    }
}

fn build_prompt(_query: &str, _repl_history: &str) -> genai::chat::ChatRequest {
    // TODO
    genai::chat::ChatRequest::default()
}
