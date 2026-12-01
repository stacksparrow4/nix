# rai design constraints

Pi-inspired Rust coding agent. Read before changing architecture. This file records intent; the code is the reference for behaviour.

## Trust
- `wrapper/` is trusted, host-side, reviewed carefully. `agent/` is untrusted and runs in `box` sandboxes. `rai-tools` (`agent/tools`) is no more trusted than the commands it runs.
- Wrapper must not depend on agent crates or parse the client↔server protocol. Data flows only trusted → untrusted.
- Agent cannot create sandboxes; only the supervisor and `rai __sandbox` do.
- Each server only mounts its own workspace's `sandboxes/`, so it can reach only that workspace's tool boxes.
- Sandbox identity comes from the trusted `<id>.json` path, never from the sandbox.
- Providers, models and credentials come only from `$XDG_CONFIG_HOME/rai/config.json`. Only the server box gets it, mounted read-only at `/rai/user-config.json`; it is never in env, argv or the internal `/rai/config.json`. The wrapper only checks it exists; the agent parses it. Clients only ever see `ModelInfo` (provider name, api, id, context window).
- The client box has no network and no tool sockets. Tools never cross the client↔server protocol.
- A TUI may use the shared sandboxes and its own session only. Beyond that check the server trusts client requests. Prefer simple, readable code over defensive code.

## Invariants
- Workspace key = shared cwd path only (or `general`). No flag may change it; all cwd launches share one DB and one set of sandboxes.
- Launch flags only pick the starting mode and model. They are a soft default, not a limit.
- Sandbox mode and model are per-TUI state, sent with every `Submit`. Generations fix their model for their whole run.
- Models are referred to as `<provider>/<id>`; provider names cannot contain `/`, ids can.
- The system prompt is one per workspace, the same in every mode, never mentions the mode, and is not stored in the tree.
- Generations belong to the server, not a connection, and fix their sandbox for their whole run.
- Session sandboxes are one per TUI and never reused.
- A tool call and its result share one turn node. Every stored turn has all calls answered.

## Non-obvious choices (do not "simplify")
- Two locks: supervisor holds `server.lock` (passed as fd 3) for its lifetime; `launch.lock` serialises launchers.
- Launcher holds a connection to the server until its client exits, to prevent the server exiting before the client connects. It reads only the first byte (`hello`) and discards the rest.
- Sandbox lifetime is its single server connection; the server connects to sandboxes, never the reverse.
- Turns store `provider`/`api`/`model` for cross-provider replay and usage attribution. `provider` is the user's config name, `api` the provider type.
- Each provider `type` is a module in `agent/ai` with its own `Settings` (including `models`) and a `build` function, plus one variant in `registry::ProviderConfig`. A provider instance serves all its models; the model id is passed per request.
- No schema migrations: bump `SCHEMA_VERSION` and old databases are refused.
- TLS uses rustls+ring to avoid building `aws-lc-sys` under `buildRustCrate`.
- TUI is inline (scrollback), not alternate screen; only the tree graph uses the alternate screen.

## Rejected
Pi-style sessions, compaction, branch summaries, labels, extensions, server→client commands, sandbox-initiated connections to the server, reusing session sandboxes across TUIs.

## Future-proofing
- Branch file isolation belongs to the tool sandbox.
- New sandbox types (`--vm`, `--remote`) are new modes with their own metadata; the system prompt does not change.

## Copied from pi (`modules/pkgs/pi/wrapper/src/`)
`agent/tools/src/main.rs` ← `remote.rs` (protocol has diverged: one connection, request ids); `wrapper/src/prompt.rs` ← `prompt.rs` (guidelines only). Port fixes.

## Todo
- Steering and follow-up messages like pi: submitting on a branch with a running generation queues a steer (delivered after the current tool calls) or a follow-up (delivered when the generation finishes) instead of being blocked.
- `AGENTS.md` loading (when, and whether to store it).
- Flags: `--vm --remote --local --agents --notes --bare --search --system --allow-testing`, with their prompt variants.
- Client options: initial prompt, headless/RPC client.
- More provider types (Anthropic, OpenAI responses, ...).
- Thinking level (client-held, sent with `Submit`).
- Cost display, thinking level colours for the editor border.
- Port pi extensions: ask-mode, goal, brave-search, notify, subagent, btw, footer, cache-warming, openrouter.
