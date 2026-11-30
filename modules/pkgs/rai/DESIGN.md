# rai design constraints

Pi-inspired Rust coding agent. Read before changing architecture.

## Processes
- Launcher (`wrapper/`, host): per `rai` invocation. Starts or joins the workspace server, starts its own tool sandbox, runs one client, then tears down its tool sandbox.
- Supervisor (`rai __serve`, host): one per workspace. Owns only the server sandbox. Has no flags.
- Server box: store + LLM proxy + event broadcast. Has credentials and network. No tool sockets.
- Client box: TUI + the whole agent loop. No network. Mounts `/rai/run` (ro, `server.sock`) and `/rai/tools` (ro, `rai-tools.sock`). `config.json` holds socket, system prompt, label.
- Tool box: one per launch, `box --docker` with that launch's flags, runs `rai-tools`. Child of the launcher with pdeathsig; stderr appends to `<ws>/tools.log`.

## Crates (`agent/`)
`ai` provider trait + OpenAI-compatible impl; `tree` SQLite store; `agent` loop (`Agent`, `TurnStore`); `sandbox` `rai-tools` client; `protocol` wire types; `runtime` server (store, proxy, broadcast, disconnect cleanup); `client` connection, `RemoteProvider`, `RemoteStore`, `Runner`; `tui`; `cli` (`rai-agent` binary, role from `config.json`); `tools` (`rai-tools`).

## Trust
- `wrapper/`: trusted, host-side, reviewed carefully. `agent/`: untrusted, runs in `box` sandboxes. `rai-tools` (`agent/tools`) is no more trusted than the commands it runs.
- Wrapper must not depend on agent crates or parse the client↔server protocol. Data flows only trusted → untrusted.
- Agent cannot create sandboxes; only launchers do.
- Credentials come from `$XDG_CONFIG_HOME/rai/auth.json` (`{"baseUrl", "apiKey", "model"}`), read by the launcher and passed as `RAI_*` env to the supervisor. Host `RAI_*` env is ignored. Only the server box gets credentials (env, never in `config.json` or argv). Clients reach the LLM only through the server proxy.
- Server trusts client writes and does not re-validate them. Prefer simple, readable code over defensive code.

## Protocol (client ↔ server)
- Reads: `Children`, `Exchange`, `Path`, `PathSummaries`, `Node`, `Search`.
- Writes: `InsertNode`, `UpdateNode`, `InsertGeneration`, `UpdateGeneration`. Server computes `fork_kind` for user nodes under `submit_lock`.
- LLM: `Stream { request }` returns streamed `StreamEvent`s; `Cancel { id }` stops it. Server is a pure proxy and knows nothing about turns.
- All writes go through the server `Writer` and are broadcast on one global channel; lagging clients get `Resync`.
- `Hello` carries `workspace`, `provider`, `api`, `model`; the client stamps them into turns.
- Tools never cross this protocol: the client calls `rai-tools.sock` directly.

## Generations
- A generation belongs to the client that started it. No limit on concurrent generations in server or agent; the TUI currently allows one per client (`own` set).
- Abort is local: the client cancels its loop and sends `Cancel`. Clients cannot abort other clients' generations.
- On client disconnect the server aborts that connection's running nodes and generations (same as `Store::recover`).
- Sandbox label and system prompt are not stored in the tree.

## TUI
- Pi look: moonfly colours (`tui/src/theme.rs`), markdown via `pulldown-cmark`, code highlighting via `syntect` (`regex-fancy`, no oniguruma).
- Inline, not alternate screen: chat goes to the terminal scrollback. `term::Screen` diffs the whole document (chat, spinner, editor, footer) and rewrites from the first changed line; if that line has scrolled off, it clears screen and scrollback and reprints. Branch switches and Ctrl-T/Ctrl-O rely on this.
- The tree is a full-screen graph (radare2 `VV` style) on the alternate screen, opened with `<space><space>` in normal mode. Compact: one box per exchange. Detailed: one box per node.
- Status messages are chat notices, not stored in the tree, and dropped on redraw.
- Tool durations are stored in `ToolResult.duration_ms` by the agent loop. Running tools show client-side elapsed time.

## Non-obvious choices (do not "simplify")
- Two locks: supervisor holds `server.lock` (passed as fd 3) for its lifetime; `launch.lock` serialises launchers.
- Launcher holds a connection to the server until its client exits, to prevent the server exiting before the client connects. It reads only the first byte (`hello`) and discards the rest.
- Workspace key = shared cwd path only (or `general`). No flag may change it; ro and rw launches share one DB.
- Different flags per launch are allowed; each launch gets its own tool sandbox, so nothing is compared.
- Turns store `provider`/`api`/`model` for cross-provider replay and usage attribution.
- A tool call and its result share one turn node. Every stored turn has all calls answered.
- TLS uses rustls+ring to avoid building `aws-lc-sys` under `buildRustCrate`.

## Rejected
Sessions, compaction, branch summaries, labels, extensions, server-side tool execution, server→client commands, cross-client abort.

## Future-proofing
- Branch file isolation belongs to the tool sandbox.
- `rai-tools` requests do not carry generation/node IDs (pi bridge protocol unchanged).

## Copied from pi (`modules/pkgs/pi/wrapper/src/`)
`agent/tools/src/main.rs` ← `remote.rs`; `prompt.rs` ← `prompt.rs`; `tools.rs` ← `backend.rs`. Port fixes.

## Todo
- Multi-stream UI (multiple own generations per client, status bar count).
- `AGENTS.md` loading (when, and whether to store it).
- Flags: `--vm --remote --local --agents --notes --bare --search --system --allow-testing`, with their prompt variants.
- Client options: initial prompt, headless/RPC (must run the agent loop and tools too).
- Providers, model selection, thinking level (client-held, apply to the next prompt).
- Cost display, context window, thinking level colours for the editor border.
- Port pi extensions: ask-mode, goal, brave-search, notify, subagent, btw, footer, cache-warming, openrouter.
