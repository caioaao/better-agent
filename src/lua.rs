use crate::{chat, repl, response};

pub struct LuaRepl {
    pub history: Vec<repl::Entry>,
    pub runtime: mlua::Lua,
}

impl LuaRepl {
    pub fn new() -> Self {
        let runtime = mlua::Lua::new();
        Self::setup_agent(&runtime);
        Self {
            history: Vec::new(),
            runtime,
        }
    }

    pub fn new_with(runtime: mlua::Lua) -> Self {
        Self::setup_agent(&runtime);
        LuaRepl {
            history: Vec::new(),
            runtime,
        }
    }

    fn setup_agent(runtime: &mlua::Lua) {
        // Initialize app_data slot for response
        runtime.set_app_data::<Option<response::Response>>(None);

        // Create agent.respond function
        let respond_fn = runtime
            .create_function(|lua, value: mlua::Value| {
                // Convert Lua value to string via tostring()
                let text: String = lua
                    .coerce_string(value)?
                    .map(|s| s.to_string_lossy())
                    .unwrap_or_else(|| "nil".to_string());

                // Store response (overwrites previous - last call wins)
                let mut slot = lua
                    .app_data_mut::<Option<response::Response>>()
                    .expect("Response slot not initialized");
                *slot = Some(response::Response {
                    answer: vec![chat::MessageContent::Text(text)],
                });

                Ok(())
            })
            .expect("Failed to create respond function");

        // Create agent table and register globally
        let agent = runtime
            .create_table()
            .expect("Failed to create agent table");
        agent
            .set("respond", respond_fn)
            .expect("Failed to set respond");
        runtime
            .globals()
            .set("agent", agent)
            .expect("Failed to register agent");
    }

    pub async fn eval(&mut self, source_code: &str) -> anyhow::Result<Option<response::Response>> {
        // Clear any previous response
        if let Some(mut slot) = self.runtime.app_data_mut::<Option<response::Response>>() {
            *slot = None;
        }

        // Execute Lua code
        self.runtime
            .load(source_code)
            .exec_async()
            .await
            .map_err(|e| anyhow::anyhow!("Lua error: {}", e))?;

        // Extract and return response (if any)
        Ok(self
            .runtime
            .app_data_mut::<Option<response::Response>>()
            .and_then(|mut slot| slot.take()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn agent_respond_returns_value() {
        let mut repl = LuaRepl::new();
        let result = repl.eval(r#"agent.respond("hello")"#).await.unwrap();

        assert!(result.is_some());
        let response = result.unwrap();
        assert_eq!(response.answer.len(), 1);
        match &response.answer[0] {
            chat::MessageContent::Text(text) => assert_eq!(text, "hello"),
        }
    }

    #[tokio::test]
    async fn no_respond_returns_none() {
        let mut repl = LuaRepl::new();
        let result = repl.eval(r#"local x = 1 + 1"#).await.unwrap();

        assert!(result.is_none());
    }

    #[tokio::test]
    async fn last_respond_wins() {
        let mut repl = LuaRepl::new();
        let result = repl
            .eval(
                r#"
                agent.respond("first")
                agent.respond("second")
                agent.respond("last")
            "#,
            )
            .await
            .unwrap();

        assert!(result.is_some());
        let response = result.unwrap();
        match &response.answer[0] {
            chat::MessageContent::Text(text) => assert_eq!(text, "last"),
        }
    }

    #[tokio::test]
    async fn respond_clears_between_evals() {
        let mut repl = LuaRepl::new();

        // First eval with response
        let result1 = repl.eval(r#"agent.respond("first")"#).await.unwrap();
        assert!(result1.is_some());

        // Second eval without response
        let result2 = repl.eval(r#"local x = 1"#).await.unwrap();
        assert!(result2.is_none());
    }

    #[tokio::test]
    async fn respond_converts_numbers_to_string() {
        let mut repl = LuaRepl::new();
        let result = repl.eval(r#"agent.respond(42)"#).await.unwrap();

        assert!(result.is_some());
        match &result.unwrap().answer[0] {
            chat::MessageContent::Text(text) => assert_eq!(text, "42"),
        }
    }
}
