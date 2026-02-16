# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Build Commands

```bash
cargo build          # Build the project
cargo test           # Run all tests
cargo test <name>    # Run a specific test (e.g., cargo test agent_respond)
```

## Architecture Overview

**better-agent** is a Rust library for building AI agents that execute Lua code in a sandboxed REPL environment. The core loop is: LLM generates Lua → sandboxed execution → response or error fed back to LLM.

### Core Components

- **Agent** (`src/agent.rs`): Orchestrates the LLM-REPL loop. Calls LLM with query + REPL history, executes returned Lua, repeats until `agent.respond()` is called.

- **LuaRepl** (`src/lua.rs`): Sandboxed Lua 5.4 runtime using mlua. Key features:
  - Sandbox: Blocks `io`, `require`, `load`, `dofile`, `debug`, `coroutine`, metatables, and dangerous `os` functions. Only `os.time` and `os.date` are allowed.
  - Resource limits: 16MB memory, 1M instruction timeout to prevent infinite loops.
  - `agent.respond(value)`: Lua function that signals completion and returns a response. Last call wins.
  - History tracking: Records all source code and errors for LLM context.

- **REPL History** (`src/repl.rs`): Formats execution history as XML for LLM prompts. Truncates outputs >10k chars.

- **GenAIClient** (`src/llm.rs`): Wrapper around the `genai` crate for LLM calls.

- **Response/Chat types** (`src/response.rs`, `src/chat.rs`): Data structures for agent responses and message content.

### Key Patterns

The Lua sandbox uses `app_data` to pass responses back to Rust:
```rust
runtime.set_app_data::<Option<Response>>(None);  // Initialize slot
// In respond function: store response in slot
// After eval: extract response from slot
```

History format fed to LLM:
```xml
<repl_history>
  <code lang="lua">...</code>
  <output>...</output>
  <error>...</error>
</repl_history>
```
