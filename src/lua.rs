use mlua::MultiValue;
use tracing::{debug, instrument, trace, warn};

use crate::{chat, repl, response};

pub struct LuaRepl {
    pub history: Vec<repl::Entry>,
    pub runtime: mlua::Lua,
}

impl LuaRepl {
    /// Creates a new LuaRepl with a sandboxed runtime.
    pub fn new() -> Self {
        let runtime =
            Self::create_sandboxed_runtime().expect("Failed to create sandboxed Lua runtime");
        Self::setup_agent(&runtime);
        Self {
            history: Vec::new(),
            runtime,
        }
    }

    /// Creates a LuaRepl with a provided runtime.
    /// WARNING: The provided runtime will have sandbox applied.
    pub fn new_with(runtime: mlua::Lua) -> Self {
        Self::apply_sandbox(&runtime).expect("Failed to apply sandbox");
        Self::setup_agent(&runtime);
        LuaRepl {
            history: Vec::new(),
            runtime,
        }
    }

    /// Returns documentation for LLM agents about the Lua sandbox.
    pub fn agent_instructions() -> &'static str {
        r#"<lua_runtime>
  <task_completion>
    Call agent.push_response(value) to return results. Multiple calls accumulate.
    Use print(...) for debugging - output appears in your context.
  </task_completion>

  <environment>
    Sandboxed Lua 5.4. Variables persist between executions.
    Available: string, table, math, utf8, os.time(), os.date()
    Blocked: io, require, load, debug, coroutines, metatables
  </environment>

  <example>
    local sum = 0
    for i = 1, 10 do sum = sum + i end
    print("sum=" .. sum)  -- debugging
    agent.push_response(sum)  -- returns 55
  </example>
</lua_runtime>"#
    }

    /// Evaluates Lua code with error recovery to history.
    #[instrument(skip(self), fields(code_len = source_code.len()))]
    pub async fn eval(&mut self, source_code: &str) -> anyhow::Result<Option<response::Response>> {
        // Record source code in history
        self.history
            .push(repl::Entry::SourceCode(source_code.to_string()));

        // Clear any previous response
        if let Some(mut slot) = self.runtime.app_data_mut::<Option<response::Response>>() {
            *slot = None;
        }

        // Clear output buffer
        if let Some(mut buffer) = self.runtime.app_data_mut::<Vec<String>>() {
            buffer.clear();
        }

        let result = self
            .runtime
            .load(source_code)
            .eval_async::<MultiValue>()
            .await;

        // Drain output buffer to history
        if let Some(mut buffer) = self.runtime.app_data_mut::<Vec<String>>() {
            for output in buffer.drain(..) {
                self.history.push(repl::Entry::Output(output));
            }
        }

        match result {
            Ok(values) => {
                // Add result of the evaluation to the output
                values.iter().for_each(|value| {
                    self.history
                        .push(repl::Entry::Output(format!("{:#?}", value)))
                });

                // Successful execution - extract response if any
                let response = self
                    .runtime
                    .app_data_mut::<Option<response::Response>>()
                    .and_then(|mut slot| slot.take());

                if response.is_some() {
                    debug!("agent.push_response() called - response ready");
                }

                Ok(response)
            }
            Err(lua_error) => {
                // Capture error to history for LLM learning
                let error_message = Self::format_lua_error(&lua_error);
                warn!(error = %error_message, "Lua execution error (captured to history)");
                self.history
                    .push(repl::Entry::Output(error_message.clone()));

                Ok(None)
            }
        }
    }

    /// Creates a sandboxed Lua runtime.
    fn create_sandboxed_runtime() -> mlua::Result<mlua::Lua> {
        trace!("Creating sandboxed Lua runtime");
        let lua = mlua::Lua::new();
        Self::apply_sandbox(&lua)?;
        trace!("Sandbox applied successfully");
        Ok(lua)
    }

    /// Sandboxes os module, keeping only time and date.
    fn sandbox_os_module(lua: &mlua::Lua) -> mlua::Result<()> {
        let globals = lua.globals();
        let os_table: mlua::Table = globals.get("os")?;

        // Extract safe functions before removing the module
        let os_time: mlua::Function = os_table.get("time")?;
        let os_date: mlua::Function = os_table.get("date")?;

        // Create restricted os table with only safe functions
        let safe_os = lua.create_table()?;
        safe_os.set("time", os_time)?;
        safe_os.set("date", os_date)?;

        globals.set("os", safe_os)?;
        Ok(())
    }

    /// Applies sandbox restrictions to block dangerous functions.
    fn apply_sandbox(lua: &mlua::Lua) -> mlua::Result<()> {
        // First, preserve safe os functions before blocking
        Self::sandbox_os_module(lua)?;

        let globals = lua.globals();
        let nil = mlua::Value::Nil;

        // File I/O
        globals.set("io", nil.clone())?;
        globals.set("file", nil.clone())?;

        // Code loading
        globals.set("require", nil.clone())?;
        globals.set("dofile", nil.clone())?;
        globals.set("load", nil.clone())?;
        globals.set("loadfile", nil.clone())?;
        globals.set("loadstring", nil.clone())?;
        globals.set("package", nil.clone())?;

        // Debug/introspection (Lua::new() already excludes debug, but be explicit)
        globals.set("debug", nil.clone())?;
        globals.set("rawget", nil.clone())?;
        globals.set("rawset", nil.clone())?;
        globals.set("rawequal", nil.clone())?;
        globals.set("rawlen", nil.clone())?;
        globals.set("getmetatable", nil.clone())?;
        globals.set("setmetatable", nil.clone())?;

        // Memory control
        globals.set("collectgarbage", nil.clone())?;

        // Coroutines
        globals.set("coroutine", nil)?;

        Ok(())
    }

    fn setup_agent(runtime: &mlua::Lua) {
        // Initialize app_data slots
        runtime.set_app_data::<Option<response::Response>>(None);
        runtime.set_app_data::<Vec<String>>(Vec::new());

        // Create custom print function that captures output
        let print_fn = runtime
            .create_function(|lua, args: mlua::Variadic<mlua::Value>| {
                // Convert args to strings, join with tabs (like Lua's print)
                let output: String = args
                    .iter()
                    .map(|v| {
                        lua.coerce_string(v.clone())
                            .ok()
                            .flatten()
                            .map(|s| s.to_string_lossy())
                            .unwrap_or_else(|| "nil".to_string())
                    })
                    .collect::<Vec<_>>()
                    .join("\t");

                // Append to output buffer
                let mut buffer = lua
                    .app_data_mut::<Vec<String>>()
                    .expect("Output buffer not initialized");
                buffer.push(output);

                Ok(())
            })
            .expect("Failed to create print function");

        runtime
            .globals()
            .set("print", print_fn)
            .expect("Failed to set print");

        // Create agent.push_response function
        let push_response_fn = runtime
            .create_function(|lua, value: mlua::Value| {
                let text: String = lua
                    .coerce_string(value)?
                    .map(|s| s.to_string_lossy())
                    .unwrap_or_else(|| "nil".to_string());

                // Append to response
                let mut slot = lua
                    .app_data_mut::<Option<response::Response>>()
                    .expect("Response slot not initialized");
                match slot.as_mut() {
                    Some(response) => {
                        response.answer.push(chat::MessageContent::Text(text));
                    }
                    None => {
                        *slot = Some(response::Response {
                            answer: vec![chat::MessageContent::Text(text)],
                        });
                    }
                }

                Ok(())
            })
            .expect("Failed to create push_response function");

        // Create agent table and register globally
        let agent = runtime
            .create_table()
            .expect("Failed to create agent table");
        agent
            .set("push_response", push_response_fn)
            .expect("Failed to set push_response");
        runtime
            .globals()
            .set("agent", agent)
            .expect("Failed to register agent");
    }

    /// Formats a Lua error for history storage and display.
    fn format_lua_error(error: &mlua::Error) -> String {
        match error {
            mlua::Error::RuntimeError(msg) => format!("RuntimeError: {}", msg),
            mlua::Error::SyntaxError { message, .. } => format!("SyntaxError: {}", message),
            mlua::Error::MemoryError(msg) => format!("MemoryError: {}", msg),
            mlua::Error::CallbackError { traceback, cause } => {
                format!("CallbackError: {}\nTraceback:\n{}", cause, traceback)
            }
            _ => format!("{}", error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn agent_push_response_returns_value() {
        let mut repl = LuaRepl::new();
        let result = repl.eval(r#"agent.push_response("hello")"#).await.unwrap();

        assert!(result.is_some());
        let response = result.unwrap();
        assert_eq!(response.answer.len(), 1);
        match &response.answer[0] {
            chat::MessageContent::Text(text) => assert_eq!(text, "hello"),
        }
    }

    #[tokio::test]
    async fn no_push_response_returns_none() {
        let mut repl = LuaRepl::new();
        let result = repl.eval(r#"local x = 1 + 1"#).await.unwrap();

        assert!(result.is_none());
    }

    #[tokio::test]
    async fn multiple_push_responses_accumulate() {
        let mut repl = LuaRepl::new();
        let result = repl
            .eval(
                r#"
                agent.push_response("first")
                agent.push_response("second")
                agent.push_response("third")
            "#,
            )
            .await
            .unwrap();

        assert!(result.is_some());
        let response = result.unwrap();
        assert_eq!(response.answer.len(), 3);
        match &response.answer[0] {
            chat::MessageContent::Text(text) => assert_eq!(text, "first"),
        }
        match &response.answer[1] {
            chat::MessageContent::Text(text) => assert_eq!(text, "second"),
        }
        match &response.answer[2] {
            chat::MessageContent::Text(text) => assert_eq!(text, "third"),
        }
    }

    #[tokio::test]
    async fn push_response_clears_between_evals() {
        let mut repl = LuaRepl::new();

        // First eval with response
        let result1 = repl.eval(r#"agent.push_response("first")"#).await.unwrap();
        assert!(result1.is_some());

        // Second eval without response
        let result2 = repl.eval(r#"local x = 1"#).await.unwrap();
        assert!(result2.is_none());
    }

    #[tokio::test]
    async fn push_response_converts_numbers_to_string() {
        let mut repl = LuaRepl::new();
        let result = repl.eval(r#"agent.push_response(42)"#).await.unwrap();

        assert!(result.is_some());
        match &result.unwrap().answer[0] {
            chat::MessageContent::Text(text) => assert_eq!(text, "42"),
        }
    }

    #[test]
    fn agent_instructions_contains_key_docs() {
        let instructions = LuaRepl::agent_instructions();
        assert!(instructions.contains("agent.push_response"));
        assert!(instructions.contains("print"));
    }

    // === Sandbox Verification Tests ===

    #[tokio::test]
    async fn blocked_io_module() {
        let mut repl = LuaRepl::new();
        let _ = repl.eval("local f = io.open('test.txt', 'r')").await;
        assert_eq!(repl.history.len(), 2);
        assert!(matches!(repl.history[1], repl::Entry::Output(_)));
    }

    #[tokio::test]
    async fn blocked_os_execute() {
        let mut repl = LuaRepl::new();
        let _ = repl.eval("os.execute('ls')").await;
        assert_eq!(repl.history.len(), 2);
        assert!(matches!(repl.history[1], repl::Entry::Output(_)));
    }

    #[tokio::test]
    async fn blocked_os_getenv() {
        let mut repl = LuaRepl::new();
        let _ = repl.eval("os.getenv('PATH')").await;
        assert_eq!(repl.history.len(), 2);
        assert!(matches!(repl.history[1], repl::Entry::Output(_)));
    }

    #[tokio::test]
    async fn allowed_os_time() {
        let mut repl = LuaRepl::new();
        let result = repl
            .eval("agent.push_response(tostring(os.time()))")
            .await
            .unwrap();
        assert!(result.is_some());
    }

    #[tokio::test]
    async fn allowed_os_date() {
        let mut repl = LuaRepl::new();
        let result = repl
            .eval("agent.push_response(os.date('%Y-%m-%d'))")
            .await
            .unwrap();
        assert!(result.is_some());
    }

    #[tokio::test]
    async fn blocked_require() {
        let mut repl = LuaRepl::new();
        let _ = repl.eval("require('os')").await;
        assert_eq!(repl.history.len(), 2);
        assert!(matches!(repl.history[1], repl::Entry::Output(_)));
    }

    #[tokio::test]
    async fn blocked_load() {
        let mut repl = LuaRepl::new();
        let _ = repl.eval("load('print(1)')()").await;
        assert_eq!(repl.history.len(), 2);
        assert!(matches!(repl.history[1], repl::Entry::Output(_)));
    }

    #[tokio::test]
    async fn blocked_dofile() {
        let mut repl = LuaRepl::new();
        let _ = repl.eval("dofile('/etc/passwd')").await;
        assert_eq!(repl.history.len(), 2);
        assert!(matches!(repl.history[1], repl::Entry::Output(_)));
    }

    #[tokio::test]
    async fn blocked_collectgarbage() {
        let mut repl = LuaRepl::new();
        let _ = repl.eval("collectgarbage('collect')").await;
        assert_eq!(repl.history.len(), 2);
        assert!(matches!(repl.history[1], repl::Entry::Output(_)));
    }

    #[tokio::test]
    async fn blocked_coroutine() {
        let mut repl = LuaRepl::new();
        let _ = repl.eval("coroutine.create(function() end)").await;
        assert_eq!(repl.history.len(), 2);
        assert!(matches!(repl.history[1], repl::Entry::Output(_)));
    }

    #[tokio::test]
    async fn blocked_rawset() {
        let mut repl = LuaRepl::new();
        let _ = repl.eval("rawset(_G, 'x', 1)").await;
        assert_eq!(repl.history.len(), 2);
        assert!(matches!(repl.history[1], repl::Entry::Output(_)));
    }

    #[tokio::test]
    async fn blocked_getmetatable() {
        let mut repl = LuaRepl::new();
        let _ = repl.eval("getmetatable('')").await;
        assert_eq!(repl.history.len(), 2);
        assert!(matches!(repl.history[1], repl::Entry::Output(_)));
    }

    // === Error Recovery Tests ===

    #[tokio::test]
    async fn error_captured_in_history() {
        let mut repl = LuaRepl::new();

        let _ = repl.eval("error('test error')").await;

        // Should have source code and error in history
        assert_eq!(repl.history.len(), 2);
        assert!(matches!(repl.history[0], repl::Entry::SourceCode(_)));
        assert!(matches!(repl.history[1], repl::Entry::Output(_)));

        if let repl::Entry::Output(msg) = &repl.history[1] {
            assert!(msg.contains("test error"));
        }
    }

    #[tokio::test]
    async fn syntax_error_captured() {
        let mut repl = LuaRepl::new();

        let _ = repl.eval("this is not valid lua!!").await;

        assert!(
            repl.history
                .iter()
                .any(|e| matches!(e, repl::Entry::Output(_)))
        );
    }

    #[tokio::test]
    async fn eval_works_after_error() {
        let mut repl = LuaRepl::new();

        let _ = repl.eval("error('test error')").await;
        let response = repl.eval("local x = 42").await;

        assert!(response.is_ok());

        // Should have source code and error in history
        assert_eq!(repl.history.len(), 3);
        assert!(matches!(repl.history[0], repl::Entry::SourceCode(_)));
        assert!(matches!(repl.history[1], repl::Entry::Output(_)));
        assert!(matches!(repl.history[2], repl::Entry::SourceCode(_)));

        if let repl::Entry::Output(msg) = &repl.history[1] {
            assert!(msg.contains("test error"));
        }
    }

    // === Print Capture Tests ===

    #[tokio::test]
    async fn print_captured_in_history() {
        let mut repl = LuaRepl::new();

        let _ = repl.eval(r#"print("hello")"#).await;

        // Should have source code and output
        assert_eq!(repl.history.len(), 2);
        assert!(matches!(&repl.history[0], repl::Entry::SourceCode(_)));
        assert!(matches!(&repl.history[1], repl::Entry::Output(s) if s == "hello"));
    }

    #[tokio::test]
    async fn multiple_prints_create_separate_entries() {
        let mut repl = LuaRepl::new();

        let _ = repl
            .eval(
                r#"
            print("first")
            print("second")
            print("third")
        "#,
            )
            .await;

        // Should have source code + 3 outputs
        assert_eq!(repl.history.len(), 4);
        assert!(matches!(&repl.history[1], repl::Entry::Output(s) if s == "first"));
        assert!(matches!(&repl.history[2], repl::Entry::Output(s) if s == "second"));
        assert!(matches!(&repl.history[3], repl::Entry::Output(s) if s == "third"));
    }

    #[tokio::test]
    async fn print_with_multiple_args_joins_with_tabs() {
        let mut repl = LuaRepl::new();

        let _ = repl.eval(r#"print("a", "b", "c")"#).await;

        assert!(matches!(&repl.history[1], repl::Entry::Output(s) if s == "a\tb\tc"));
    }

    #[tokio::test]
    async fn print_converts_numbers() {
        let mut repl = LuaRepl::new();

        let _ = repl.eval(r#"print(42)"#).await;

        assert!(matches!(&repl.history[1], repl::Entry::Output(s) if s == "42"));
    }

    #[tokio::test]
    async fn print_buffer_clears_between_evals() {
        let mut repl = LuaRepl::new();

        let _ = repl.eval(r#"print("first eval")"#).await;
        let _ = repl.eval(r#"print("second eval")"#).await;

        // Should have 4 entries: src1, out1, src2, out2
        assert_eq!(repl.history.len(), 4);
        assert!(matches!(&repl.history[1], repl::Entry::Output(s) if s == "first eval"));
        assert!(matches!(&repl.history[3], repl::Entry::Output(s) if s == "second eval"));
    }

    #[tokio::test]
    async fn local_vars_dont_persist_between_evals() {
        let mut repl = LuaRepl::new();
        // First call has access to x
        let _ = repl
            .eval(
                r#"
        local x = 42
        print("first eval:", x)
        "#,
            )
            .await;

        // Second call should not have access to `x` anymore
        let _ = repl.eval(r#"print("second eval:", x)"#).await;

        // Should have 4 entries: src1, out1, src2, out2
        assert_eq!(repl.history.len(), 4);
        assert!(matches!(&repl.history[1], repl::Entry::Output(s) if s == "first eval:\t42"));
        assert!(matches!(&repl.history[3], repl::Entry::Output(s) if s == "second eval:\tnil"));
    }

    #[tokio::test]
    async fn returned_expressions_go_to_output() {
        let mut repl = LuaRepl::new();

        let response = repl.eval(r#""Hi!""#).await;
        assert!(matches!(response, Ok(None)));

        assert_eq!(repl.history.len(), 2);
        assert!(matches!(&repl.history[1], repl::Entry::Output(s) if s == r#""Hi!""#));
    }
}
