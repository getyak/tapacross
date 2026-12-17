# Optional standard-API planner

The default planner is the Codex app-server, signed in with a ChatGPT account.
For an API-billed setup, or for another provider, `scripts/tapacross_api_planner.py`
implements the small slice of the app-server protocol used by `src/agent.rs`
and calls the model API directly. The Codex backend is unchanged.

It currently understands two provider kinds:

| `kind` | Request shape | Example |
| --- | --- | --- |
| `responses` | `POST {base_url}/responses` with `store: true` and function tools | OpenAI API |
| `chat_completions` | `POST {base_url}/chat/completions` with function tools | DeepSeek and other OpenAI-compatible APIs |

Copy `scripts/tapacross_api_planner.example.json` to
`$HOME/.config/sidehand/planner.json`, fill in credentials, and set the
absolute path of the bridge script in `bridge`. Keep the file mode at `0600`.
Change `active` to the provider key you want to use. A new TapAcross turn or
a newly launched app picks the provider at `thread/start`; restart TapAcross
after switching providers.

`scripts/tap_planner_provider.py` lists the configured providers, and
`scripts/tap_planner_provider.py deepseek` changes the active one. Restart the
app afterwards.

OpenAI's subscription API-credit grant is not valid for requests sent through
Codex. The `responses` kind is a separate standard Responses API client and
uses that grant through normal API billing. A regular paid API key works the
same way. DeepSeek requests use its native base URL and model name.

The bridge reads one JSON request per line on stdin and writes JSON responses
and notifications on stdout. It implements `initialize`, `initialized`,
`thread/start`, `turn/start`, `turn/interrupt`, and the
`item/tool/call`/`item/agentMessage/delta`/`item/completed`/`turn/completed`
events that TapAcross consumes. Tool results come back through TapAcross's
existing verified device adapters; the bridge never dispatches a device action
itself.

To keep the shared `$HOME/.local/bin/codex` wrapper for other callers, dispatch
to the bridge only when the working directory is
`$HOME/.cache/sidehand/session` and an active provider exists in the planner
config. `SIDEHAND_PLANNER_CONFIG` can point at a different config file.

This bridge is an optional, experimental integration. A future native
implementation could move the provider interface into Rust and add the same
configuration surface to the app.
