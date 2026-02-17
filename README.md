# better-agent

A better approach to building AI agents.

**Status**: Alpha - API is unstable and will change

## What is this?

A Rust library for building AI agents that run Lua code in a sandboxed REPL. The basic idea: LLM generates Lua code, we execute it safely, feed the results back to the LLM, and repeat until the agent calls `push_response()`.

## Features

- Sandboxed Lua execution
- Iterative LLM-REPL loop
- History tracking for context
- Response accumulation across multiple iterations

## Development

You'll need [Nix](https://nixos.org/download.html) with flakes enabled.

```bash
# Enter the development environment
nix develop

# Or use direnv for automatic activation
direnv allow

# Then use cargo as normal
cargo build
cargo test
cargo run --example basic
```

The Nix environment handles the Rust toolchain and dependencies.

## Documentation

See [CLAUDE.md](./CLAUDE.md) for architecture details.

## License

MIT
