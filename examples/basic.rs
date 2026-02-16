use better_agent::{agent::Agent, llm::GenAIClient, lua::LuaRepl};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Initialize tracing subscriber (controlled via RUST_LOG env var)
    // Example: RUST_LOG=debug cargo run --example basic
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .init();

    // Create the Lua REPL (sandboxed environment)
    let repl = LuaRepl::new();

    // Create the LLM client (uses OPENAI_API_KEY or ANTHROPIC_API_KEY env var)
    // See genai crate docs for supported models
    let llm = GenAIClient::new("gpt-4o-mini")?;

    // Create the agent
    let mut agent = Agent::new(repl, llm);

    // Ask a question - the agent will generate and execute Lua code to solve it
    let response = agent.call("What is the sum of the first 10 prime numbers?").await?;

    // Print the response
    for content in &response.answer {
        println!("{}", content);
    }

    Ok(())
}
