use std::collections::HashMap;

use mlua::MultiValue;
use tracing::{debug, instrument, trace, warn};

use crate::{chat, repl, response};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LuaDocTyp {
    Function,
    Scope,
}

#[derive(Debug, Clone)]
pub struct LuaDoc {
    pub typ: LuaDocTyp,
    pub description: String,
}

pub struct LuaRepl {
    pub history: Vec<repl::Entry>,
    pub runtime: mlua::Lua,
    docs: HashMap<String, LuaDoc>,
}

impl LuaRepl {
    /// Creates a new LuaRepl with a sandboxed runtime.
    pub fn new() -> Self {
        let runtime =
            Self::create_sandboxed_runtime().expect("Failed to create sandboxed Lua runtime");
        Self::setup_agent(&runtime);
        let mut repl = Self {
            history: Vec::new(),
            runtime,
            docs: HashMap::new(),
        };
        repl.setup_builtin_docs();
        repl.sync_docs_to_lua();
        repl
    }

    /// Creates a LuaRepl with a provided runtime.
    /// WARNING: The provided runtime will have sandbox applied.
    pub fn new_with(runtime: mlua::Lua) -> Self {
        Self::apply_sandbox(&runtime).expect("Failed to apply sandbox");
        Self::setup_agent(&runtime);
        let mut repl = LuaRepl {
            history: Vec::new(),
            runtime,
            docs: HashMap::new(),
        };
        repl.setup_builtin_docs();
        repl.sync_docs_to_lua();
        repl
    }

    /// Register documentation for a path (e.g., "agent.push_response").
    pub fn register_docs(&mut self, path: &str, doc: LuaDoc) {
        self.docs.insert(path.to_string(), doc);
        self.sync_docs_to_lua();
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

    /// Syncs the docs HashMap to the Lua runtime as a nested `docs` global table.
    fn sync_docs_to_lua(&self) {
        let lua = &self.runtime;
        let docs_table = lua.create_table().expect("Failed to create docs table");

        for (path, doc) in &self.docs {
            self.set_nested_doc(&docs_table, path, doc);
        }

        lua.globals()
            .set("docs", docs_table)
            .expect("Failed to set docs global");
    }

    /// Sets a doc entry at a nested path (e.g., "agent.push_response" -> docs.agent.push_response).
    fn set_nested_doc(&self, root: &mlua::Table, path: &str, doc: &LuaDoc) {
        let lua = &self.runtime;
        let parts: Vec<&str> = path.split('.').collect();

        // Navigate/create intermediate tables
        let mut current = root.clone();
        for (i, part) in parts.iter().enumerate() {
            if i == parts.len() - 1 {
                // Last part: get or create table and set doc fields
                let next: mlua::Value = current.get(*part).expect("Failed to get table");
                let doc_table = match next {
                    mlua::Value::Table(t) => t,
                    mlua::Value::Nil => {
                        let new_table = lua.create_table().expect("Failed to create doc table");
                        current
                            .set(*part, new_table.clone())
                            .expect("Failed to set doc table");
                        new_table
                    }
                    _ => panic!("Expected table at path segment: {}", part),
                };
                let typ_str = match doc.typ {
                    LuaDocTyp::Function => "function",
                    LuaDocTyp::Scope => "scope",
                };
                doc_table.set("typ", typ_str).expect("Failed to set typ");
                doc_table
                    .set("description", doc.description.as_str())
                    .expect("Failed to set description");
            } else {
                // Intermediate part: get or create table
                let next: mlua::Value = current.get(*part).expect("Failed to get table");
                current = match next {
                    mlua::Value::Table(t) => t,
                    mlua::Value::Nil => {
                        let new_table = lua.create_table().expect("Failed to create table");
                        current
                            .set(*part, new_table.clone())
                            .expect("Failed to set table");
                        new_table
                    }
                    _ => panic!("Expected table at path segment: {}", part),
                };
            }
        }
    }

    /// Registers built-in documentation for the sandbox.
    fn setup_builtin_docs(&mut self) {
        // Agent scope
        self.docs.insert(
            "agent".to_string(),
            LuaDoc {
                typ: LuaDocTyp::Scope,
                description: "Agent control functions".to_string(),
            },
        );
        self.docs.insert(
            "agent.push_response".to_string(),
            LuaDoc {
                typ: LuaDocTyp::Function,
                description: "Returns a value from the agent. Multiple calls accumulate. Value is converted to string.".to_string(),
            },
        );

        // Print function
        self.docs.insert(
            "print".to_string(),
            LuaDoc {
                typ: LuaDocTyp::Function,
                description: "Prints values to output for debugging. Multiple args joined with tabs.".to_string(),
            },
        );

        // OS module
        self.docs.insert(
            "os".to_string(),
            LuaDoc {
                typ: LuaDocTyp::Scope,
                description: "Operating system functions (sandboxed)".to_string(),
            },
        );
        self.docs.insert(
            "os.time".to_string(),
            LuaDoc {
                typ: LuaDocTyp::Function,
                description: "Returns current Unix timestamp".to_string(),
            },
        );
        self.docs.insert(
            "os.date".to_string(),
            LuaDoc {
                typ: LuaDocTyp::Function,
                description: "Formats date/time. Usage: os.date(format, time?)".to_string(),
            },
        );

        // Standard library scopes (no individual functions)
        self.docs.insert(
            "string".to_string(),
            LuaDoc {
                typ: LuaDocTyp::Scope,
                description: "String manipulation functions".to_string(),
            },
        );
        self.docs.insert(
            "table".to_string(),
            LuaDoc {
                typ: LuaDocTyp::Scope,
                description: "Table manipulation functions".to_string(),
            },
        );
        self.docs.insert(
            "math".to_string(),
            LuaDoc {
                typ: LuaDocTyp::Scope,
                description: "Mathematical functions".to_string(),
            },
        );
        self.docs.insert(
            "utf8".to_string(),
            LuaDoc {
                typ: LuaDocTyp::Scope,
                description: "UTF-8 support functions".to_string(),
            },
        );

        // Built-in globals
        self.docs.insert(
            "type".to_string(),
            LuaDoc {
                typ: LuaDocTyp::Function,
                description: "Returns the type of a value as a string".to_string(),
            },
        );
        self.docs.insert(
            "tonumber".to_string(),
            LuaDoc {
                typ: LuaDocTyp::Function,
                description: "Converts a value to a number".to_string(),
            },
        );
        self.docs.insert(
            "tostring".to_string(),
            LuaDoc {
                typ: LuaDocTyp::Function,
                description: "Converts a value to a string".to_string(),
            },
        );
        self.docs.insert(
            "pairs".to_string(),
            LuaDoc {
                typ: LuaDocTyp::Function,
                description: "Iterator for all key-value pairs in a table".to_string(),
            },
        );
        self.docs.insert(
            "ipairs".to_string(),
            LuaDoc {
                typ: LuaDocTyp::Function,
                description: "Iterator for integer keys 1, 2, ... in a table".to_string(),
            },
        );
        self.docs.insert(
            "next".to_string(),
            LuaDoc {
                typ: LuaDocTyp::Function,
                description: "Returns next key-value pair in a table".to_string(),
            },
        );
        self.docs.insert(
            "select".to_string(),
            LuaDoc {
                typ: LuaDocTyp::Function,
                description: "Returns arguments after index, or count with '#'".to_string(),
            },
        );
        self.docs.insert(
            "error".to_string(),
            LuaDoc {
                typ: LuaDocTyp::Function,
                description: "Raises an error with a message".to_string(),
            },
        );
        self.docs.insert(
            "assert".to_string(),
            LuaDoc {
                typ: LuaDocTyp::Function,
                description: "Raises error if condition is false".to_string(),
            },
        );
        self.docs.insert(
            "pcall".to_string(),
            LuaDoc {
                typ: LuaDocTyp::Function,
                description: "Calls function in protected mode, returns success and result/error".to_string(),
            },
        );
        self.docs.insert(
            "xpcall".to_string(),
            LuaDoc {
                typ: LuaDocTyp::Function,
                description: "Like pcall but with custom error handler".to_string(),
            },
        );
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

    // === Docs Table Tests ===

    #[tokio::test]
    async fn docs_table_exists() {
        let mut repl = LuaRepl::new();
        let result = repl
            .eval("agent.push_response(type(docs))")
            .await
            .unwrap();
        assert!(result.is_some());
        match &result.unwrap().answer[0] {
            chat::MessageContent::Text(text) => assert_eq!(text, "table"),
        }
    }

    #[tokio::test]
    async fn docs_has_nested_structure() {
        let mut repl = LuaRepl::new();
        let result = repl
            .eval("agent.push_response(docs.agent.push_response.description)")
            .await
            .unwrap();
        assert!(result.is_some());
        match &result.unwrap().answer[0] {
            chat::MessageContent::Text(text) => {
                assert!(text.contains("Returns a value from the agent"));
            }
        }
    }

    #[tokio::test]
    async fn docs_has_typ_field() {
        let mut repl = LuaRepl::new();
        let result = repl
            .eval("agent.push_response(docs.agent.typ)")
            .await
            .unwrap();
        assert!(result.is_some());
        match &result.unwrap().answer[0] {
            chat::MessageContent::Text(text) => assert_eq!(text, "scope"),
        }

        let mut repl2 = LuaRepl::new();
        let result2 = repl2
            .eval("agent.push_response(docs.print.typ)")
            .await
            .unwrap();
        assert!(result2.is_some());
        match &result2.unwrap().answer[0] {
            chat::MessageContent::Text(text) => assert_eq!(text, "function"),
        }
    }

    #[tokio::test]
    async fn docs_register_custom_docs() {
        let mut repl = LuaRepl::new();
        repl.register_docs(
            "custom.my_func",
            LuaDoc {
                typ: LuaDocTyp::Function,
                description: "My custom function".to_string(),
            },
        );
        let result = repl
            .eval("agent.push_response(docs.custom.my_func.description)")
            .await
            .unwrap();
        assert!(result.is_some());
        match &result.unwrap().answer[0] {
            chat::MessageContent::Text(text) => assert_eq!(text, "My custom function"),
        }
    }

    #[tokio::test]
    async fn docs_builtin_globals_documented() {
        let mut repl = LuaRepl::new();
        let result = repl
            .eval("agent.push_response(docs.pairs.typ)")
            .await
            .unwrap();
        assert!(result.is_some());
        match &result.unwrap().answer[0] {
            chat::MessageContent::Text(text) => assert_eq!(text, "function"),
        }
    }

    #[tokio::test]
    async fn docs_stdlib_scopes_documented() {
        let mut repl = LuaRepl::new();
        let result = repl
            .eval("agent.push_response(docs.string.typ)")
            .await
            .unwrap();
        assert!(result.is_some());
        match &result.unwrap().answer[0] {
            chat::MessageContent::Text(text) => assert_eq!(text, "scope"),
        }
    }
}
