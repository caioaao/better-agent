use genai::chat::{ChatMessage, ChatRequest};
use tracing::{debug, info, instrument};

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

    #[instrument(skip(self), fields(iterations))]
    pub async fn call(self: &mut Self, query: &str) -> anyhow::Result<Response> {
        info!("Starting agent call");
        let mut response = None;
        let mut iteration = 0;

        while response.is_none() {
            iteration += 1;
            debug!(iteration, "Agent loop iteration");

            let repl_history = repl::format_history(&self.repl.history);
            let prompt = build_prompt(query, &repl_history);
            let llm_response = self.llm.call(prompt).await?;
            response = self.repl.eval(&llm_response.source_code).await?
        }

        tracing::Span::current().record("iterations", iteration);
        info!(iteration, "Agent call completed");
        response.ok_or_else(|| anyhow::anyhow!("Empty response"))
    }
}

fn build_prompt(query: &str, repl_history: &str) -> ChatRequest {
    let system_prompt = format!(
        r#"You are a Lua code executor. Your role is to write Lua code to solve user queries.

OUTPUT RULES:
- Output ONLY executable Lua code
- No explanations, no markdown formatting, no prose
- Use print() for debugging output

TASK COMPLETION:
- Call agent.push_response(value) to return your final answer
- This is the ONLY way to complete a task

{instructions}

ITERATION:
- Variables persist between code executions
- If you see errors in repl history, read them and fix your code"#,
        instructions = LuaRepl::agent_instructions()
    );

    let user_message = format!("<query>{query}</query>\n\n{repl_history}");

    ChatRequest::from_system(system_prompt).append_message(ChatMessage::user(user_message))
}
