# SQWAKOXY — ACP GUI Client for Sqwakvox

```
███████╗  ██████╗  ██╗    ██╗  █████╗  ██╗  ██╗  ██████╗  ██╗  ██╗ ██╗   ██╗
██╔════╝ ██╔═══██╗ ██║    ██║ ██╔══██╗ ██║ ██╔╝ ██╔═══██╗ ╚██╗██╔╝ ╚██╗ ██╔╝
███████╗ ██║   ██║ ██║ █╗ ██║ ███████║ █████╔╝  ██║   ██║  ╚███╔╝   ╚████╔╝
╚════██║ ██║▄▄ ██║ ██║███╗██║ ██╔══██║ ██╔═██╗  ██║   ██║  ██╔██╗    ╚██╔╝
███████║ ╚██████╔╝ ╚███╔███╔╝ ██║  ██║ ██║  ██╗ ╚██████╔╝ ██╔╝ ██╗    ██║
╚══════╝  ╚══▀▀═╝   ╚══╝╚══╝  ╚═╝  ╚═╝ ╚═╝  ╚═╝  ╚═════╝  ╚═╝  ╚═╝    ╚═╝
```

[![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange)](https://www.rust-lang.org)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)

**SQWAKOXY** is an ACP GUI client for [Sqwakvox](README-SQWAKVOX.md). It is a native
Rust desktop presenter that talks to the Sqwakvox **Agent Client Protocol (ACP)**
server over stdio JSON-RPC 2.0, so you can drive Sqwakvox documents and chat from a
regular GUI window instead of a terminal.

Sqwakvox itself is a local AI multi-document assistant: it ingests PDFs, EPUBs,
Markdown, and documentation sites with IBM Docling, then answers questions through
LangChain and Mozilla `any-llm`, with domain guardrails, PII redaction, and
financial/SWE expert modes. SQWAKOXY is the desktop front end for that engine.

## What it does

- **Document canvas** — load, seek, and page through documents rendered by Sqwakvox.
- **Chat and prompting** — send `session/prompt` turns with the active document page
  and selection as context, and stream replies back into the chat pane.
- **Tool-call and permission dialogs** — review the agent's tool calls and approve or
  deny permissions without leaving the window.
- **Domain and model pickers** — switch between the registered Sqwakvox expert
  domains (`financial`, `swe`) and the available language models.
- **Live progress** — show ingestion, tool-call, and guardrail updates as they arrive.
- **Cancellation** — stop an in-flight turn with `session/cancel`.

## Workspace layout

| Crate | Purpose |
|---|---|
| `crates/gui` | The XFCE Linux desktop presenter (`sqwakvox-gui`) |
| `crates/acp` | ACP client/session plumbing over stdio JSON-RPC 2.0 |
| `crates/doc` | Document model, page rendering, and navigation helpers |
| `crates/mock-agent` | A local mock ACP agent for UI development and tests |

## Build and run

This project targets Rust 1.88+ (edition 2024):

```bash
cargo build
cargo run -p sqwakvox-gui
```

Start the Sqwakvox ACP agent first, or let the GUI launch it:

```bash
# from the Sqwakvox checkout
uv run sqwakvox-acp --domain swe --model openai:gpt-5.5-high
```

Point the GUI at the agent command (`uv run sqwakvox-acp` or a direct
`.venv/bin/sqwakvox-acp` path) and provide the matching provider API key in the
environment, for example `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, or `GEMINI_API_KEY`.

## Development

```bash
cargo fmt
cargo clippy --workspace
cargo test
```

## License

MIT — see [LICENSE](LICENSE).
