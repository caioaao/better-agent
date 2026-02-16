use crate::{repl, response};

pub struct LuaRepl {
    pub history: Vec<repl::Entry>,
    pub runtime: mlua::Lua,
}

impl LuaRepl {
    pub fn new() -> Self {
        let runtime = mlua::Lua::new();
        Self::new_with(runtime)
    }

    pub fn new_with(runtime: mlua::Lua) -> Self {
        return LuaRepl {
            history: Vec::new(),
            runtime: runtime,
        };
    }

    pub async fn eval(&mut self, _source_code: &str) -> anyhow::Result<Option<response::Response>> {
        // TODO: implement this
        return Ok(None);
    }
}
