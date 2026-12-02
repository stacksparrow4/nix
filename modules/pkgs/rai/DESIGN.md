# rai design constraints

Pi-inspired Rust coding agent. Read before changing architecture. This file records intent; the code is the reference for behaviour.

## Trust
- `wrapper/` is trusted, host-side, reviewed carefully. `agent/` is untrusted and runs in `box` sandboxes. `rai-tools` (`agent/tools`) is no more trusted than the commands it runs.
- Wrapper must not depend on agent crates or parse the client↔server protocol. Data flows only trusted → untrusted.
- Agent cannot create sandboxes; only the supervisor and `rai __sandbox` do.
- Each server only mounts its own workspace's `sandboxes/`, so it can reach only that workspace's tool boxes.
- Sandbox identity comes from the trusted `<id>.json` path, never from the sandbox.
- `$XDG_CONFIG_HOME/rai/config.json` only holds `defaultModel`. Only the server box gets it, mounted read-only at `/rai/user-config.json`. The wrapper only checks it exists; the agent parses it.
- `rai-config.json` (project config, found by walking up from the cwd, only for launches that share the cwd) is parsed only by the wrapper and rejects unknown fields, so unsupported pi-config options fail rather than being ignored. Only `models-list` reaches the server, as `models` in `/rai/config.json`. The supervisor snapshots the resolved config to `<workspace>/project-config.json`; launchers joining a running server refuse to start if theirs differs.
- OpenRouter provider pins are global state, not workspace state: `$XDG_STATE_HOME/rai/openrouter-pins.json`, mounted read-write into the server box only at `/rai/pins.json`. The wrapper creates the file; the server owns it. Every workspace's server shares the file, so concurrent writes are last-writer-wins.
- Providers, models and credentials come only from pi: `~/.pi/agent/auth.json` (rw, OAuth refresh), `models.json` (ro) and `models-store.json` (rw), mounted into the server box only, at the same paths as the pi harness. They are never in env, argv or `/rai/config.json`. Clients only ever see `ModelInfo` (provider, api, id, context window, thinking levels).
- The client box has no network and no tool sockets. Tools never cross the client↔server protocol.
- `web_search` runs `bx` in the server box, not a tool sandbox. `~/.config/brave-search` (the Brave key) is mounted read-only into the server box only, and only for workspaces with `web_search`.
- `Complete` (Tab path completion) is a short-lived, unrecorded `!` command: the server runs a fixed `ls` in a sandbox the TUI could already submit to, and nothing is stored in the tree. It grants nothing new; it is the only request that runs in a sandbox without leaving a node.
- A TUI may use the shared sandboxes and its own session only. Beyond that check the server trusts client requests. Prefer simple, readable code over defensive code.

## Invariants
- Workspace key = shared cwd path only (or `general`, `search`, `bare`). No flag other than `--search`/`--bare` may change it; all cwd launches share one DB and one set of sandboxes.
- Tools are per workspace and fixed by its profile: standard workspaces (cwd and `general`) get `bash` and `web_search`, `search` gets `web_search` only, `bare` gets none. `search` and `bare` have no sandboxes; their only sandbox is the `none` pseudo-sandbox, whose commands fail.
- Launch flags only pick the starting mode and model. They are a soft default, not a limit. `rai-config.json`'s `git` is the same (`-c` starts in `rw_git`).
- A project's `models-list` is a hard limit enforced by the server: `Hello` lists only allowed models, `Submit` refuses others, and the default model falls back to the first entry if `defaultModel` is not allowed.
- Sandbox mode, model and thinking level are per-TUI state, sent with every `Submit`. Generations fix their model and thinking level for their whole run.
- Models are referred to as `<provider>/<id>`; provider names cannot contain `/`, ids can.
- The system prompt is one per workspace, the same in every mode, never mentions the mode, and is not stored in the tree.
- Generations belong to the server, not a connection, and fix their sandbox for their whole run.
- Session sandboxes are one per TUI and never reused.
- A tool call and its result share one turn node. Every stored turn has all calls answered.
- OpenRouter endpoint lists are fetched by `pi-bridge.mjs` (it owns pi's credential resolution) and enforced there: the server passes a pin tag with each stream request and the bridge injects `provider: {only: [tag], allow_fallbacks: false}` plus `x-openrouter-metadata: enabled`. A generation captures its pin at submit, like its model and thinking level. Only `openai-completions` models can be pinned; other transports get a view-only endpoint table.
- All model calls go through pi-ai via `pi-bridge.mjs`, a Node process owned by the server that uses pi-coding-agent's `ModelRuntime` (same `models.json`/`auth.json` semantics as pi). It runs on the `node_modules` of the pinned `pi` flake input, so rai and pi always share one pi version. If it dies, running generations fail and the next request restarts it.
- A turn's `message` is a pi-ai `AssistantMessage`, stored as opaque JSON and replayed verbatim (signatures included). While streaming it is the latest partial from the bridge; after a crash it is that partial marked `aborted`. Rust only reads it through the accessors in `rai_ai::AssistantMessage`. Turns whose message ended in `error`/`aborted` are not replayed, nor are their tool results.
- Model keys are `<pi provider id>/<model id>`. `sessionId` is the conversation's root node id; the bridge frees session resources after 30 idle minutes.
- Steering and follow-ups: submitting on a branch with a running generation queues a message on that generation (Enter = steer, Alt+Enter = follow-up). Queues are server-owned, in-memory only, and lost if the server dies. A steer is delivered after the current turn's tool calls; a follow-up when the generation would stop. Delivery is one message at a time, steers first. A delivered message finishes the current generation and starts a chained one on a new `Tail` user node under its leaf, reusing the finished generation's sandbox, model, thinking level and pin (never the TUI's current selection). So a generation is still one user node and its turns. Aborts and errors drop the queue; `Abort` and `Dequeue` return it to the requesting TUI. `!` commands cannot be queued.
- The TUI enables the kitty keyboard protocol (disambiguate flag) so Shift+Enter is distinct from Enter, falling back to xterm `modifyOtherKeys` mode 2 when the terminal does not answer the kitty query (tmux, which also needs `extended-keys on` and `extended-keys-format csi-u`). kitty keeps separate flag stacks per screen, so the alternate screen pushes and pops its own; `modifyOtherKeys` is global.
- Thinking level is client-held (starts at `medium`, clamped to the model like pi), sent with `Submit` and recorded in the turn's message.

## Non-obvious choices (do not "simplify")
- Two locks: supervisor holds `server.lock` (passed as fd 3) for its lifetime; `launch.lock` serialises launchers.
- Launcher holds a connection to the server until its client exits, to prevent the server exiting before the client connects. It reads only the first byte (`hello`) and discards the rest.
- Sandbox lifetime is its single server connection; the server connects to sandboxes, never the reverse.
- No schema migrations: bump `SCHEMA_VERSION` and old databases are refused.
- TUI is inline (scrollback), not alternate screen; only the tree graph uses the alternate screen.

## Rejected
Pi-style sessions, compaction, branch summaries, labels, extensions, server→client commands, sandbox-initiated connections to the server, reusing session sandboxes across TUIs.

## Future-proofing
- Branch file isolation belongs to the tool sandbox.
- New sandbox types (`--vm`, `--remote`) are new modes with their own metadata; the system prompt does not change.

## Copied from pi (`modules/pkgs/pi/wrapper/src/`)
`agent/tools/src/main.rs` ← `remote.rs` (protocol has diverged: one connection, request ids); `wrapper/src/prompt.rs` ← `prompt.rs` (guidelines only). Port fixes.

## Todo
- `AGENTS.md` loading (when, and whether to store it).
- Flags: `--vm --remote --local --agents --notes --system --allow-testing`, with their prompt variants, and their `rai-config.json` equivalents (`local-only`, `notes`, `allow-testing`).
- Client options: initial prompt, headless/RPC client.
- Cost display, thinking level colours for the editor border.
- Port pi extensions: ask-mode, goal, notify, subagent, btw, footer, cache-warming.
