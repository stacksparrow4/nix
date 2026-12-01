# rai design constraints

Pi-inspired Rust coding agent. Read before changing architecture.

## Processes
- Launcher (`wrapper/`, host): per `rai` invocation. Starts or joins the workspace server, in non-cwd mode starts a session sandbox, runs one TUI client.
- Supervisor (`rai __serve`, host): one per workspace. Owns the server box and, in cwd workspaces, the shared tool boxes `ro`, `rw`, `rw-git` (restarted with 1s→30s backoff). Has no flags; its plan holds only workspace name, dir and cwd.
- Session sandbox owner (`rai __sandbox <id>`, host): one per non-cwd launch, detached (`setsid`). Writes the sandbox metadata, runs one tool box, waits, cleans up `<id>.json` and `<id>/`.
- Server box: store, agent loops, LLM calls, event broadcast, sandbox pool. Has credentials and network. Mounts `/rai/db` (rw), `/rai/run` (rw), `/rai/sandboxes` (ro). `config.json` holds workspace and system prompt.
- Client box: TUI only. No network, no tool sockets. Mounts `/rai/run` (ro). `config.json` holds socket, session id (non-cwd) and starting mode.
- Tool box: `box --docker` with the mode's flags, runs `rai-tools`. Mounts only its own `<ws>/sandboxes/<id>/`. stderr appends to `<ws>/tools.log`.

## Sandboxes
- Modes: `ro`, `rw` (`.git` ro), `rw_git` in cwd workspaces (shared by all TUIs); `session` in `general` (one fresh sandbox per TUI, never reused).
- Layout: `<ws>/sandboxes/<id>.json` (`{"mode"}`, trusted, never mounted into a tool box) and `<ws>/sandboxes/<id>/rai-tools.sock`. Identity comes from the path, never from the sandbox.
- The server connects to sandboxes; sandboxes never see `server.sock`. One persistent connection per sandbox, numbered `exec`/`abort` requests and `stdout`/`stderr`/`exit`/`error` replies.
- Lifetime is the connection: `rai-tools` accepts one connection, removes its socket, and exits (killing its commands) when the connection closes, or if nobody connects within 60s.
- The server keeps a session sandbox connected while its TUI is attached or a generation uses it (the `Arc<UnixSocketSandbox>` is the lease). Shared sandboxes stay connected for the server's lifetime and are reconnected after a restart.
- A TUI may use the shared sandboxes and its own session only (checked by the server via `Attach { session }`). Session ids are random and never sent to other clients.
- Sandbox death: pending tool calls get an error result, the turn is finalized as `error`, the generation ends in `error` with "sandbox exited", and the TUI shows "sandbox gone".

## Crates (`agent/`)
`ai` provider trait + OpenAI-compatible impl; `tree` SQLite store; `agent` loop (`Agent`, `TurnStore`, `RunContext`); `sandbox` `rai-tools` client (`UnixSocketSandbox`); `protocol` wire types; `runtime` server (store, agent loops, broadcast, `SandboxPool`); `client` connection; `tui`; `cli` (`rai-agent` binary, role from `config.json`); `tools` (`rai-tools`).

## Trust
- `wrapper/`: trusted, host-side, reviewed carefully. `agent/`: untrusted, runs in `box` sandboxes. `rai-tools` (`agent/tools`) is no more trusted than the commands it runs.
- Wrapper must not depend on agent crates or parse the client↔server protocol. Data flows only trusted → untrusted.
- Agent cannot create sandboxes; only the supervisor and `rai __sandbox` do.
- Each server only mounts its own workspace's `sandboxes/`, so it can reach only that workspace's tool boxes.
- Credentials come from `$XDG_CONFIG_HOME/rai/auth.json` (`{"baseUrl", "apiKey", "model"}`), read by the launcher and passed as `RAI_*` env to the supervisor. Host `RAI_*` env is ignored. Only the server box gets credentials (env, never in `config.json` or argv).
- Server trusts client requests and does not re-validate them beyond the session check. Prefer simple, readable code over defensive code.

## Protocol (client ↔ server)
- Reads: `Children`, `Exchange`, `Path`, `PathSummaries`, `Node`, `Search`.
- `Attach { session }` returns the visible sandboxes with state (`starting`, `ready`, `gone`).
- `Submit { parent, text, sandbox }` returns the user node, generation and an optional notice. The server inserts the user node (computing `fork_kind` in the `Writer`), the generation, and runs the agent loop. Refused immediately if the sandbox is not ready.
- `Abort { generation }`: any client can abort any running generation.
- All writes go through the server `Writer` and are broadcast on one global channel; lagging clients get `Resync`. `SandboxReady`/`SandboxGone` events are filtered per connection.
- `Hello` carries `workspace`, model info and running generations.
- Tools never cross this protocol.

## Generations
- Generations belong to the server, not a connection. Closing a TUI does not stop them; the server stays up while any are running.
- Each generation records `sandbox_id` and `sandbox_mode`, fixed for its whole run. The TUI's mode is sticky and applies to the next submit.
- A TUI can run several generations: submitting is blocked only on a branch whose generation is running. Ctrl-C/Esc abort the generation of the viewed branch.
- Submitting under an exchange that ran in another session sandbox shows a notice.
- `!cmd` / `!!cmd` (pi's user bash): `Submit` text starting with `!` is a user node with `UserPayload.bash` (`command`, `exclude`, `result`: raw tail output, exit code, cancelled, truncated, error). Its generation (`model` = `bash`) runs the command in the selected sandbox with no timeout instead of the agent loop, then stores the result on the user node (`running_tools` → `complete`/`aborted`/`error`). No LLM call. It is its own exchange and a clean end for `fork_kind`. `build_messages` sends it as a user message (`Ran \`cmd\`` + output); `!!` is never sent. Ctrl-C aborts it like any generation. The TUI renders it like pi's `BashExecutionComponent` (`bash_box`).
- System prompt is one per workspace (cwd or general), the same in every mode, never mentions the mode, and is not stored in the tree.

## TUI
- Pi look: moonfly colours (`tui/src/theme.rs`), markdown via `pulldown-cmark`, code highlighting via `syntect` (`regex-fancy`, no oniguruma).
- Inline, not alternate screen: chat goes to the terminal scrollback. `term::Screen` diffs the whole document (chat, spinner, editor, footer) and rewrites from the first changed line; if that line has scrolled off, it clears screen and scrollback and reprints. Branch switches and Ctrl-T/Ctrl-O rely on this.
- The tree is a full-screen graph (radare2 `VV` style) on the alternate screen, opened with `<space><space>` in normal mode. Compact: one box per exchange. Detailed: one box per node.
- The graph has a virtual workspace root (client-side, not stored) whose children are the top-level conversations; entering it starts a new conversation. Only the conversation on the selection (or cursor) path is expanded, others are collapsed to label + running marker. Each child list shows at most 5 siblings either side of the focused one, with `‹ N more` / `N more ›` stubs.
- Shift-Tab cycles the sandbox. The footer shows the sandbox (with state) and the running generation count.
- Status messages are chat notices, not stored in the tree, and dropped on redraw.
- Tool durations are stored in `ToolResult.duration_ms` by the agent loop. Running tools show client-side elapsed time.

## Non-obvious choices (do not "simplify")
- Two locks: supervisor holds `server.lock` (passed as fd 3) for its lifetime; `launch.lock` serialises launchers.
- Launcher holds a connection to the server until its client exits, to prevent the server exiting before the client connects. It reads only the first byte (`hello`) and discards the rest.
- Workspace key = shared cwd path only (or `general`). No flag may change it; all cwd launches share one DB and one set of sandboxes.
- Launch flags only pick the starting mode (`--ro-cwd` ro, `-c` rw, `-g` rw_git). They are a soft default, not a limit.
- Turns store `provider`/`api`/`model` for cross-provider replay and usage attribution.
- A tool call and its result share one turn node. Every stored turn has all calls answered.
- No schema migrations: bump `SCHEMA_VERSION` and old databases are refused.
- TLS uses rustls+ring to avoid building `aws-lc-sys` under `buildRustCrate`.

## Rejected
Pi-style sessions, compaction, branch summaries, labels, extensions, server→client commands, sandbox-initiated connections to the server, reusing session sandboxes across TUIs.

## Future-proofing
- Branch file isolation belongs to the tool sandbox.
- New sandbox types (`--vm`, `--remote`) are new modes with their own metadata; the system prompt does not change.

## Copied from pi (`modules/pkgs/pi/wrapper/src/`)
`agent/tools/src/main.rs` ← `remote.rs` (protocol has diverged: one connection, request ids); `prompt.rs` ← `prompt.rs`. Port fixes.

## Todo
- Steering and follow-up messages like pi: submitting on a branch with a running generation queues a steer (delivered after the current tool calls) or a follow-up (delivered when the generation finishes) instead of being blocked.
- `AGENTS.md` loading (when, and whether to store it).
- Flags: `--vm --remote --local --agents --notes --bare --search --system --allow-testing`, with their prompt variants.
- Client options: initial prompt, headless/RPC client.
- Providers, model selection, thinking level (client-held, sent with `Submit`).
- Cost display, context window, thinking level colours for the editor border.
- Port pi extensions: ask-mode, goal, brave-search, notify, subagent, btw, footer, cache-warming, openrouter.
