# ACP Rust GUI Presenter: Actions & Multi-Agent Specification (XFCE Linux)

This specification defines the actions, message flows, and agent capabilities for a **Rust GUI Presenter** running on **XFCE Linux** that connects to an **Agent Client Protocol (ACP)** backend ([ACP Overview](https://agentclientprotocol.com/protocol/v1/overview)). It covers standard ACP v1/v2 methods, custom document-viewer extensions (load, seek, view), LLM prompting with tool calls, and multi-agent / subagent orchestration using the official [ACP Rust SDK (`agent-client-protocol`)](https://docs.rs/agent-client-protocol/latest/agent_client_protocol/).
---

## 0. ACP/TUI Reference
| We want to implement against is in the project Sqwakvox at /home2/app2/sqwakvox |

---

## 1. System Architecture

| Component | Role | Protocol Surface |
| :--- | :--- | :--- |
| **Rust GUI Presenter** | XFCE desktop frontend (document canvas, page controls, chat/prompt pane, tool-call & permission dialogs, subagent monitor) | Implements the ACP `Client` trait over `stdio` (JSON-RPC 2.0) |
| **ACP Backend Agent** | Orchestrates LLM turns, maintains conversation/session state, manages document engine or delegates to MCP/subagents | Implements the ACP `Agent` trait |
| **ACP Proxy / Conductor** *(optional)* | Middleware chain between Presenter and Agent that injects document tools or MCP servers without modifying the base agent | [ACP Proxy Chains](https://agentclientprotocol.com/rfds/proxy-chains) |
| **Subagents** *(optional)* | Specialized worker sessions spawned by the root Agent (e.g., OCR/parser, RAG search, code/tool runner) | [ACP Subagents (`subagent_update`)](https://agentclientprotocol.com/protocol/v1/subagents) |

---

## 2. Presenter (Client) → ACP Backend Actions

The Rust GUI initiates these JSON-RPC 2.0 requests and notifications toward the ACP backend.

### 2.1 Connection, Auth & Session Lifecycle (Standard ACP)

| Action / Method | Type | Purpose | Key Parameters / Notes |
| :--- | :--- | :--- | :--- |
| `initialize` | Request | Negotiate protocol version and exchange capabilities | Advertises `clientCapabilities` (`fs`, `terminal`, `subagents: {}`, and custom `_document` capability flags) ([Overview](https://agentclientprotocol.com/protocol/v1/overview)) |
| `authenticate` / `logout` | Request | Authenticate or end auth state if the agent requires it | Driven by `agentCapabilities.auth` ([Overview](https://agentclientprotocol.com/protocol/v1/overview)) |
| `session/new` | Request | Start a fresh conversation/document workspace session | Returns a unique `sessionId`; attaches configured MCP servers and `cwd` ([Schema](https://agentclientprotocol.com/protocol/v1/schema)) |
| `session/load` / `session/resume` | Request | Reopen a prior session (if `loadSession` is supported) | `session/load` replays history via `session/update` notifications ([Schema](https://agentclientprotocol.com/protocol/v1/schema)) |
| `session/set_mode` / `session/set_config_option` | Request | Switch agent operating mode (e.g., read-only vs. edit) or model/reasoning level | `session/set_config_option` is standard in v2 ([v2 Overview](https://agentclientprotocol.com/protocol/v2/overview)) |
| `session/cancel` | Notification | Interrupt an in-flight LLM turn or cancellable subagent | No response expected; cancels foreground work for the target `sessionId` ([Subagents](https://agentclientprotocol.com/protocol/v1/subagents)) |

### 2.2 Document Presenter Actions (Custom `_` ACP Extensions or MCP Tools)

Standard ACP focuses on code editors (`fs/*`, `terminal/*`). Because ACP reserves `_`-prefixed method names for custom capabilities ([Extensibility](https://agentclientprotocol.com/protocol/v1/overview)), the Presenter and Backend can expose typed document actions via `_doc/*` methods (supported directly as typed handlers in the [SACP / Rust SDK](https://agentclientprotocol.com/rfds/rust-sdk-v1)) or via an MCP server attached to the session.

| Action / Method | Direction | Purpose | Parameters & Expected Result |
| :--- | :--- | :--- | :--- |
| `_doc/load` | Presenter → Backend | Load a document into the backend document engine | **Params:** `sessionId`, absolute `path` (or URI), optional `password` / `options`. **Result:** `docId`, `title`, `pageCount`, `mimeType`, `outline` (TOC). |
| `_doc/close` | Presenter → Backend | Unload a document and free backend memory/cache | **Params:** `sessionId`, `docId`. **Result:** `{ ok: true }`. |
| `_doc/seek` | Presenter → Backend | Move active document cursor to a specific page or anchor | **Params:** `sessionId`, `docId`, `page` (1-based), optional `rect` / `anchor`. **Result:** `currentPage`, normalized viewport state. |
| `_doc/view_page` | Presenter → Backend | Request rendered page data for display in the XFCE GUI | **Params:** `sessionId`, `docId`, `page` (1-based), `dpi` / `scale`, `format` (`png` / `rgba` / `svg`). **Result:** image bytes/path + page dimensions + optional text layer/bounding boxes. |
| `_doc/get_text` | Presenter → Backend | Extract plain text or structured spans for a page or range | **Params:** `sessionId`, `docId`, `startPage`, `endPage`. **Result:** per-page text blocks for selection, copy, or LLM context. |
| `_doc/search` | Presenter → Backend | Search text across the loaded document | **Params:** `sessionId`, `docId`, `query`, `caseSensitive`. **Result:** list of `{ page, snippet, rects }` matches for GUI highlighting and seeking. |

### 2.3 LLM Querying & Context Injection

| Action / Method | Purpose | How the Presenter Uses It |
| :--- | :--- | :--- |
| `session/prompt` | Send a user query to the backend LLM | Sends prompt text plus active document context (e.g., current `docId`, active `page` number, selected text snippet, or rendered page image content block) so the LLM can answer grounded in what the user is viewing ([Schema](https://agentclientprotocol.com/protocol/v1/schema)). |

---

## 3. ACP Backend Agent → Presenter (Client) Actions

During a `session/prompt` turn, the backend Agent drives UI updates and requests resources from the Rust GUI.

### 3.1 Streaming Updates (`session/update` Notifications)

| `sessionUpdate` Variant | Purpose | Presenter UI Behavior |
| :--- | :--- | :--- |
| `agent_message_chunk` / `agent_thought_chunk` | Stream LLM response tokens and reasoning traces | Append markdown/text incrementally to the chat pane ([Overview](https://agentclientprotocol.com/protocol/v1/overview)). |
| `plan` | Communicate the agent's multi-step execution plan | Render a collapsible task/step checklist in the sidebar ([Tool Calls](https://agentclientprotocol.com/protocol/v1/tool-calls)). |
| `tool_call` | Announce a new tool invocation (`toolCallId`, `title`, `name`, `kind`, `status`, `locations`, `rawInput`) | Display a tool activity card with an icon mapped from `kind` (`read`, `edit`, `delete`, `move`, `search`, `execute`, `think`, `fetch`, `switch_mode`, `other`) ([Tool Calls](https://agentclientprotocol.com/protocol/v1/tool-calls)). |
| `tool_call_update` | Stream progress (`in_progress`, `completed`, `failed`), `content` (text, `diff`, `terminal`, `session`), and `rawOutput` | Update the tool card in-place; if `locations` references a document path/line or page, offer "Jump to location" or auto-follow ([Tool Calls](https://agentclientprotocol.com/protocol/v1/tool-calls)). |
| `_doc/seek_notify` *(custom)* | Agent requests the Presenter to visually jump to a cited page | Update the XFCE document canvas to the target `docId` and `page` and highlight cited regions. |
| `available_commands_update` / `usage_update` | Update slash commands, context window usage, and session cost | Refresh command autocomplete and status-bar token/cost counters ([Subagents](https://agentclientprotocol.com/protocol/v1/subagents)). |

### 3.2 Interactive Gates & Client-Hosted Capabilities

| Method (Agent → Presenter) | Purpose | Presenter Handling |
| :--- | :--- | :--- |
| `session/request_permission` | Ask user approval before executing a sensitive tool call | Show an XFCE modal/inline prompt with the `toolCall` details (`kind`, `locations`, full command/path) and `options` (`allow_once`, `allow_always`, `reject_once`, `reject_always`). Return `{ outcome: { outcome: "selected", optionId } }` or `"cancelled"` ([Tool Calls](https://agentclientprotocol.com/protocol/v1/tool-calls)). |
| `elicitation/create` | Request structured user input (or out-of-band URL auth) | Render a form dialog and return user-provided fields; send `elicitation/complete` when URL flow finishes ([Overview](https://agentclientprotocol.com/protocol/v1/overview)). |
| `fs/read_text_file` / `fs/write_text_file` | Read or write local files within the session root set | Enforce workspace/root-set checks and perform file I/O on behalf of the agent ([Overview](https://agentclientprotocol.com/protocol/v1/overview)). |
| `terminal/create`, `output`, `wait_for_exit`, `kill`, `release` | Run shell commands managed by the Presenter | Spawn/manage PTY or child processes and stream live output to embedded `terminal` tool cards ([Overview](https://agentclientprotocol.com/protocol/v1/overview)). |

---

## 4. Multi-Agent & Subagent Capabilities

When the backend uses multiple agents (for example, a **Coordinator Agent** delegating to a **Document OCR/Parser Agent**, a **RAG/Search Agent**, and a **Tool/Code Agent**), ACP supports two complementary patterns:

### 4.1 Native ACP Subagents (Child Sessions)

If the Presenter advertises `clientCapabilities.subagents: {}` during `initialize`, the root Agent can expose child agents as distinct sessions ([Subagents](https://agentclientprotocol.com/protocol/v1/subagents)):

1. **Announcement (`subagent_update`)**: The parent sends `session/update` with `sessionUpdate: "subagent_update"`, assigning a unique child `sessionId`, `title`, `description`, `cwd`, `capabilities` (`cancel`), and `state` (`running`, `requires_action`, `idle`, `unknown`).
2. **Inter-Agent Messaging (`session_message` / `session_message_chunk`)**: The backend reports messages routed between parent and child (carrying `senderSessionId` and `recipientSessionId`) so the GUI can display a multi-agent trace without confusing them with human user prompts.
3. **Independent Streams & Permissions**: Each child emits its own `tool_call`, `plan`, and `usage_update` notifications under its own `sessionId`. Any `session/request_permission` or `fs/*` request from a child carries the child's `sessionId` and passes through the Presenter's normal approval UI.
4. **Presenter Restrictions on Child Sessions**:
   - **Allowed:** Observe updates, answer `session/request_permission` / `elicitation/create` / `fs/*` / `terminal/*` requests, and send `session/cancel` *only* when the child's `capabilities.cancel` is advertised.
   - **Not Permitted:** The Presenter MUST NOT send `session/prompt`, `session/load`, `session/resume`, `session/close`, `session/set_mode`, or `session/set_config_option` directly to a child `sessionId` ([Subagents](https://agentclientprotocol.com/protocol/v1/subagents)).
5. **Cost Aggregation**: A parent's `usage_update` cost already includes all descendant subagents—the Presenter should display the root session's cost as the total rather than summing parent + child costs ([Subagents](https://agentclientprotocol.com/protocol/v1/subagents)).

### 4.2 ACP Proxy Chains (Conductor Pattern)

Using the Rust SDK's `Proxy` / Conductor model ([ACP Rust SDK](https://docs.rs/agent-client-protocol/latest/agent_client_protocol/), [Proxy Chains](https://agentclientprotocol.com/rfds/proxy-chains)), the backend can chain modular agents/proxies between the Presenter and the core LLM Agent:
- **Document Proxy:** Intercepts `_doc/*` methods or injects document-reading MCP tools into `session/new`.
- **Policy / Guardrail Proxy:** Intercepts `tool_call` or `session/request_permission` for local XFCE security rules.
- **Core LLM Agent:** Focuses purely on reasoning and tool orchestration.

---

## 5. End-to-End Interaction Flows

### Flow A: Load Document, Seek Page & Query LLM
1. **GUI → Backend:** `_doc/load` with `/home/user/docs/manual.pdf` → Backend returns `docId`, `pageCount: 42`, and `outline`.
2. **GUI → Backend:** `_doc/view_page` (`page: 1`) → GUI renders page 1 in the XFCE viewport.
3. **User:** Navigates to page 12 (`_doc/seek` + `_doc/view_page` for `page: 12`) and types *"Summarize the safety limits on this page."*
4. **GUI → Backend:** `session/prompt` with the user's question + active context (`docId`, `page: 12`, selected text or page image).
5. **Backend → GUI:** Streams `session/update` (`agent_thought_chunk`, `tool_call` `kind: "read"`/`"search"`, `agent_message_chunk`), then returns `session/prompt` response with `stopReason: "end_turn"`.

### Flow B: Agent Tool Call with Permission & Multi-Agent Delegation
1. **GUI → Backend:** `session/prompt` (*"Cross-check section 4 against all PDFs in this folder and update the summary notes."*).
2. **Backend → GUI:** Announces a child worker via `subagent_update` (`sessionId: "sess_rag_1"`, `title: "Corpus Cross-Checker"`, `state: { state: "running" }`).
3. **Child → GUI:** Sends `session/update` (`tool_call` `kind: "search"`, `status: "pending"`) and `session/request_permission` (`sessionId: "sess_rag_1"`).
4. **GUI:** Displays the permission prompt attributed to *Corpus Cross-Checker*; user clicks **Allow once** (`allow-once`).
5. **Child → GUI:** Completes search (`tool_call_update` `status: "completed"`), transitions to `state: { state: "idle", stopReason: "end_turn" }`, and sends result via `session_message` back to parent.
6. **Parent → GUI:** Emits `_doc/seek_notify` (or `tool_call` with `locations`) pointing to page 18, streams final answer, and completes the turn.

---

## 6. XFCE Linux Rust GUI Implementation Notes

- **UI Toolkit Options on XFCE (X11/GTK):**
  - `gtk4-rs` / `relm4`: Native GTK look-and-feel matching XFCE themes, built-in `DrawingArea` / `Picture` for rendered document pages, native file choosers, and modal permission dialogs.
  - `iced` or `eframe` (`egui`): Immediate/elm-style pure-Rust rendering with simple texture upload for document pages and fast custom layouts.
- **Async Runtime Bridge:** Run `tokio` + `agent-client-protocol` (`Client`) on a background task communicating with the spawned ACP backend over `stdin`/`stdout` JSON-RPC 2.0, forwarding `session/update` and `session/request_permission` events to the GUI thread via an async channel (`tokio::sync::mpsc` / `async-channel`).
- **TUI Parity Checklist:** When aligning with your reference TUI, map each TUI keybinding/command directly to either a Presenter-side action (`_doc/load`, `_doc/seek`, `session/cancel`), a `session/prompt` slash command, or a `session/request_permission` response handler.
