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

## Screenshot

![SQWAKOXY showing a Fair Work Commission financial statement next to ACP Chat rendering a colored diverging bar chart](screenshots/sqwakoxy-acp-agent-fin-chart-expand-color.png)

*ACP Chat rendering a colored diverging bar chart for a financial document — green
bars for gains, red for losses — next to the document canvas. The active document
page, domain, model, and provider key are all visible in the top bar.*

## What it does

- **Document canvas** — load, seek, and page through documents rendered by Sqwakvox,
  with outline navigation and page/zoom controls. Text-backed documents (plain text,
  Markdown, HTML, EPUB) are drawn with headings, re-flowed paragraphs, lists and
  horizontal rules in a proportional font, and the text stays selectable for copying.
  CSV files render as aligned table pages with a repeated header row and whole rows
  per page, and Word, Excel, and PowerPoint documents (`.docx`, `.xlsx`, `.pptx`)
  open as rendered PDFs through LibreOffice — falling back to extracted text when it
  is not installed.
- **Agent document control** — the connected agent drives the presenter through the
  `_doc/*` extension methods advertised at handshake: load and close documents, jump
  to a page, render one page as an image (or return its text), pull text for a page
  range, and search — so it can answer from *part* of a document instead of reading
  whole files into its context.
- **Web pages** — type an `http(s)` address in the top-bar address bar (or pass it
  on the command line) to open a web page as a document. Pages are rendered for
  real with a headless Chromium-family browser — falling back to the plain-text
  HTML reader when no browser is installed — and the source URL is passed to the
  connected agent with every prompt.
- **Chat and prompting** — send `session/prompt` turns with the active document page
  and selection as context, and stream replies back into the chat pane.
- **Tool-call and permission dialogs** — review the agent's tool calls and approve or
  deny permissions without leaving the window.
- **Domain and model pickers** — switch between the registered Sqwakvox expert
  domains (`financial`, `swe`) and the available language models.
- **Colored chart rendering** — inline `text` bar and sparkline charts are drawn with
  colors, so gains and losses (or colored ANSI output) are readable at a glance.
- **Session API keys** — set or clear provider keys from the in-app key dialog, or
  with the agent's `/key` command.
- **Live progress** — show ingestion, tool-call, and guardrail updates as they arrive.
- **Cancellation** — stop an in-flight turn with `session/cancel`.

## Requirements

- Rust 1.88 or newer (edition 2024).
- A Linux graphical desktop session; the GUI targets XFCE and native `eframe`/`egui`
  windows.
- A Sqwakvox checkout with the `sqwakvox-acp` agent (see
  [README-SQWAKVOX.md](README-SQWAKVOX.md)), or the bundled mock agent for UI
  development.
- For web pages: `curl` (or `wget`) to fetch them, and a Chromium-family browser
  (`chromium`, `google-chrome`, …) plus Poppler (`pdfinfo`, `pdftocairo`,
  `pdftotext`) to turn the render into pages. Without a browser the page is
  still opened, as plain text.
- For `.docx`, `.xlsx`, and `.pptx`: LibreOffice (`soffice`) converts them into
  rendered PDFs, cached under `~/.cache/sqwakvox/office/`. Without LibreOffice
  these files still open, as extracted text with headings, tables, and slide
  titles preserved.

## Workspace layout

| Crate | Purpose |
|---|---|
| `crates/gui` | The XFCE Linux desktop presenter (`sqwakvox-gui`) |
| `crates/acp` | ACP client/session plumbing over stdio JSON-RPC 2.0 |
| `crates/doc` | Document model, page rendering, and navigation helpers |
| `crates/mock-agent` | A local mock ACP agent for UI development and tests |

## Build and run

```bash
cargo build
cargo run -p sqwakvox-gui
```

You can also open a document directly:

```bash
cargo run -p sqwakvox-gui -- /path/to/document.pdf
```

### Open a web page

Enter an address in the top-bar field and press **Load** (or pass it as an
argument):

```bash
cargo run -p sqwakvox-gui -- https://example.com/docs
```

Bare addresses such as `example.com/docs` get an `https://` scheme. The page is
fetched with `curl`, rendered to pages by headless Chromium, and cached under
`~/.cache/sqwakvox/web/` so both sides can read the same copy. The source URL is
attached to every `session/prompt` as presenter context (prefix text, `_meta._document.url`,
and a resource link), so the connected agent always knows which page is on
screen — and pages the agent opens from its own `/docs` listing are opened here
too.

### Connect a real Sqwakvox agent

Start the Sqwakvox ACP agent first, or let the GUI launch it:

```bash
# from the Sqwakvox checkout
uv run sqwakvox-acp --domain swe --model openai:gpt-5.5-high
```

Point the GUI at the agent command (`uv run sqwakvox-acp` or a direct
`.venv/bin/sqwakvox-acp` path) using the command field in the top bar, or set the
default before launch:

```bash
DEFAULT_SQWAKOX_ACP="uv run sqwakvox-acp" cargo run -p sqwakvox-gui
```

Provide the matching provider API key in the environment, for example
`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, or `GEMINI_API_KEY`, or enter it in the
in-app key dialog. You can also start the GUI against the bundled mock agent with
`cargo run -p sqwakvox-mock-agent` if you only want to exercise the interface.

## Configuration

| Variable | Purpose |
|---|---|
| `DEFAULT_SQWAKOX_ACP` | Default ACP agent command. Overrides the built-in fallback and can still be changed in the top bar. |
| `RUST_LOG` | `tracing` filter for GUI and ACP logs, for example `RUST_LOG=debug`. |
| `OPENAI_API_KEY` / `ANTHROPIC_API_KEY` / `GEMINI_API_KEY` | Provider keys read by the agent (or set per session with `/key`). |

Slash commands such as `/open`, `/page`, `/more`, `/docs`, `/switch`, `/model`,
`/key`, and `/status` are advertised by the connected agent, so the command palette
reflects whatever the active Sqwakvox build supports.

## Development

```bash
cargo fmt
cargo clippy --workspace
cargo test
```

Use the mock agent for fast UI iteration when a full Sqwakvox checkout is not
available. Its prompt keywords demo specific flows — `permission`, `elicit`,
`terminal`, `seek <page>` and `docs`, the last of which drives the presenter's
`_doc/load`, `_doc/get_text`, `_doc/seek`, `_doc/view_page` and `_doc/search`
handlers end to end (add `close` to include `_doc/close`). Logging can be raised
without a rebuild:

```bash
RUST_LOG=debug cargo run -p sqwakvox-gui
```

## Troubleshooting

- **No window appears** — run the GUI from a graphical session with a valid
  `DISPLAY` or `WAYLAND_DISPLAY`; headless shells cannot open the native window.
- **Agent fails to connect** — check the command in the top bar and
  `DEFAULT_SQWAKOX_ACP`, then look at `RUST_LOG=debug` output for stdio/JSON-RPC
  errors.
- **Authentication errors** — confirm the provider key is set for the model you
  selected, either in the environment or through the key dialog.

## License

MIT — see [LICENSE](LICENSE).
