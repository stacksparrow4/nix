import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import {
  getAgentDir,
  type ExtensionAPI,
  type ExtensionCommandContext,
  type ExtensionContext,
} from "@earendil-works/pi-coding-agent";

type Program = "blue" | "red";
type Setting = Program | null;
type Model = ExtensionContext["model"];

const ENTRY = "daybreak";
const PROGRAMS: readonly Program[] = ["blue", "red"];
const OPTIONS = [...PROGRAMS, "off"];
const SUPPORTED: ReadonlyArray<{ provider: string; api: string }> = [
  { provider: "openai-codex", api: "openai-codex-responses" },
  { provider: "openai", api: "openai-responses" },
];
const DEFAULT_PATH = join(getAgentDir(), "sessions", "daybreak.json");

function isProgram(value: unknown): value is Program {
  return PROGRAMS.includes(value as Program);
}

function isSetting(value: unknown): value is Setting {
  return value === null || isProgram(value);
}

function supports(model: Model): boolean {
  return !!model && SUPPORTED.some((s) => s.provider === model.provider && s.api === model.api);
}

function fromEnv(): Setting | undefined {
  const value = process.env.PI_DAYBREAK?.trim();
  if (!value) return undefined;
  if (value === "off") return null;
  if (isProgram(value)) return value;
  throw new Error(`Invalid PI_DAYBREAK '${value}'; expected blue, red or off`);
}

function fromSession(ctx: ExtensionContext): Setting | undefined {
  const entries = ctx.sessionManager.getBranch();
  for (let i = entries.length - 1; i >= 0; i--) {
    const entry = entries[i];
    if (entry.type !== "custom" || entry.customType !== ENTRY) continue;
    const program = (entry.data as { program?: unknown } | undefined)?.program;
    if (isSetting(program)) return program;
  }
  return undefined;
}

function loadDefault(): Setting {
  try {
    const program = JSON.parse(readFileSync(DEFAULT_PATH, "utf8"))?.program;
    if (isSetting(program)) return program;
  } catch {}
  return null;
}

function saveDefault(program: Setting): void {
  try {
    writeFileSync(DEFAULT_PATH, `${JSON.stringify({ program })}\n`);
  } catch {}
}

export default function (pi: ExtensionAPI) {
  let program: Setting = null;
  let last: Program = "blue";

  function label(model: Model): string | undefined {
    if (!program) return undefined;
    return supports(model) ? `daybreak:${program}` : `daybreak:${program} (n/a)`;
  }

  function publish(ctx: ExtensionContext, model: Model = ctx.model): void {
    const text = label(model);
    pi.events.emit("daybreak:state", { program, label: text });
    if (ctx.hasUI) ctx.ui.setStatus("daybreak", text);
  }

  function apply(model: Model, payload: unknown): unknown {
    if (!program || !supports(model) || !payload || typeof payload !== "object") return undefined;
    (payload as Record<string, unknown>).access_programs = { cyber: `daybreak_${program}` };
    return payload;
  }

  function set(next: Setting, ctx: ExtensionCommandContext): void {
    program = next;
    if (next) last = next;
    pi.appendEntry(ENTRY, { program: next });
    saveDefault(next);
    publish(ctx);
    if (!ctx.hasUI) return;
    if (!next) {
      ctx.ui.notify("Daybreak off", "info");
    } else if (supports(ctx.model)) {
      ctx.ui.notify(`Daybreak ${next}`, "info");
    } else {
      const model = ctx.model ? `${ctx.model.provider}/${ctx.model.id}` : "no model";
      ctx.ui.notify(`Daybreak ${next} (not sent for ${model})`, "warning");
    }
  }

  pi.on("session_start", (_event, ctx) => {
    let initial: Setting | undefined;
    try {
      initial = fromEnv();
    } catch (error) {
      if (ctx.hasUI) ctx.ui.notify(error instanceof Error ? error.message : String(error), "error");
    }
    program = initial !== undefined ? initial : (fromSession(ctx) ?? loadDefault());
    if (program) last = program;
    publish(ctx);
  });

  pi.on("model_select", (event, ctx) => publish(ctx, event.model));

  pi.on("session_shutdown", (_event, ctx) => {
    if (ctx.hasUI) ctx.ui.setStatus("daybreak", undefined);
  });

  pi.on("before_provider_request", (event, ctx) => apply(ctx.model, event.payload));

  pi.events.on("provider:transform-payload", (data) => {
    const request = data as { model: Model; payload: unknown };
    request.payload = apply(request.model, request.payload) ?? request.payload;
  });

  pi.on("message_end", (event, ctx) => {
    const message = event.message as { role?: string; stopReason?: string };
    if (message.role !== "assistant" || message.stopReason !== "error") return;
    if (!program || !supports(ctx.model) || !ctx.hasUI) return;
    ctx.ui.notify(
      `The request failed with Daybreak ${program} on. If this account is not enrolled in Daybreak, run /daybreak off.`,
      "warning",
    );
  });

  pi.registerCommand("daybreak", {
    description: "Toggle Daybreak, or set it with blue, red or off",
    getArgumentCompletions: (prefix) => {
      const items = OPTIONS.filter((o) => o.startsWith(prefix.trim())).map((o) => ({ value: o, label: o }));
      return items.length ? items : null;
    },
    handler: async (args: string, ctx: ExtensionCommandContext) => {
      const arg = args.trim();
      if (arg === "") return set(program ? null : last, ctx);
      if (arg === "off") return set(null, ctx);
      if (isProgram(arg)) return set(arg, ctx);
      if (ctx.hasUI) ctx.ui.notify(`Unknown Daybreak option '${arg}'; use blue, red or off`, "error");
    },
  });
}
