# ACP Model Selection & API Key Support

Implemented both from the ACP client side.

## What changed

### Model selection

- The existing ACP `model` config option now tracks the model per ACP session.
- Added `/model` to list available models and `/model <provider:model>` to switch, e.g.:

  ```text
  /model anthropic:claude-4.6
  ```

- Model changes emit a `ConfigOptionUpdate` so the client picker stays in sync.

### API keys

- Added `/key` commands:

  ```text
  /key                              # show key status for each provider
  /key anthropic sk-ant-...         # store a key for this session
  /key sk-ant-...                   # use the current model's provider
  /key clear anthropic              # clear one provider key
  /key clear                        # clear all session keys
  ```

- Keys are stored in memory per ACP session, never persisted, and never echoed back.
- `/status` now shows the session model and where its key comes from (`session key`,
  `environment key`, or `key not set`).

## Implementation notes

- `DocSession.ask()` now accepts `remember=False`, so ACP can pass per-session
  model/key credentials without mutating the shared session defaults.
- Files changed:
  - `src/sqwakvox/acp_presenter.py`
  - `src/sqwakvox/doc_session.py`
  - `README.md`
  - `tests/test_acp_presenter.py`
  - `tests/test_doc_session.py`

## Verification

- `ruff check` passes.
- ACP + DocSession tests: **46 passed**.

## Notes

ACP config options only support select/boolean values, so a free-text API key cannot be
exposed as a config option. The slash command is the portable path across ACP clients;
launch-time environment variables still work as before and are preferable for unattended
deployments.
