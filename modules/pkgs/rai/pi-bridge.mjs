import { homedir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";

const write = process.stdout.write.bind(process.stdout);
for (const level of ["log", "info", "warn", "debug"]) console[level] = console.error;

const PARTIAL_INTERVAL_MS = 50;
const SESSION_IDLE_MS = 30 * 60 * 1000;
const SESSION_SWEEP_MS = 60 * 1000;

const send = (msg) => write(`${JSON.stringify(msg)}\n`);
const message = (e) => (e instanceof Error ? e.message : String(e));

let runtime;
let ModelRuntime;
let cleanupSessionResources;
let getSupportedThinkingLevels;

try {
	({ ModelRuntime } = await import("@earendil-works/pi-coding-agent"));
	({ cleanupSessionResources, getSupportedThinkingLevels } = await import("@earendil-works/pi-ai"));

	const dir = join(homedir(), ".pi", "agent");
	runtime = await ModelRuntime.create({
		authPath: join(dir, "auth.json"),
		modelsPath: join(dir, "models.json"),
		modelsStorePath: join(dir, "models-store.json"),
	});
	const error = runtime.getError();
	if (error) console.error(`pi models: ${error}`);

	const models = (await runtime.getAvailable()).map((m) => ({
		provider: m.provider,
		api: m.api,
		model: m.id,
		context_window: m.contextWindow,
		thinking_levels: getSupportedThinkingLevels(m),
	}));
	send({ type: "ready", models });
} catch (e) {
	send({ type: "fatal", error: message(e) });
	process.exit(1);
}

const controllers = new Map();
const sessions = new Map();

function useSession(id, delta) {
	if (!id) return;
	const session = sessions.get(id) ?? { active: 0, last: 0 };
	session.active += delta;
	session.last = Date.now();
	sessions.set(id, session);
}

setInterval(() => {
	const now = Date.now();
	for (const [id, session] of sessions) {
		if (session.active === 0 && now - session.last > SESSION_IDLE_MS) {
			cleanupSessionResources(id);
			sessions.delete(id);
		}
	}
}, SESSION_SWEEP_MS).unref();

function findModel(key) {
	const slash = key.indexOf("/");
	if (slash <= 0) return undefined;
	return runtime.getModel(key.slice(0, slash), key.slice(slash + 1));
}

async function stream({ id, model: key, context, reasoning, sessionId }) {
	const model = findModel(key);
	if (!model) {
		send({ type: "failed", id, error: `Unknown model '${key}'` });
		return;
	}

	const controller = new AbortController();
	controllers.set(id, controller);
	useSession(sessionId, 1);

	let latest;
	let timer;
	const flush = () => {
		timer = undefined;
		if (latest) send({ type: "partial", id, message: latest });
		latest = undefined;
	};

	try {
		const events = runtime.streamSimple(model, context, {
			reasoning: reasoning === "off" ? undefined : reasoning,
			sessionId,
			signal: controller.signal,
		});
		for await (const event of events) {
			if (event.partial) {
				latest = event.partial;
				timer ??= setTimeout(flush, PARTIAL_INTERVAL_MS);
			}
		}
		clearTimeout(timer);
		const result = await events.result();
		send({ type: "done", id, message: { ...result, thinkingLevel: reasoning } });
	} catch (e) {
		clearTimeout(timer);
		send({ type: "failed", id, error: message(e) });
	} finally {
		controllers.delete(id);
		useSession(sessionId, -1);
	}
}

const input = createInterface({ input: process.stdin, crlfDelay: Infinity });
input.on("line", (line) => {
	if (!line.trim()) return;
	let msg;
	try {
		msg = JSON.parse(line);
	} catch (e) {
		console.error(`pi bridge: invalid request: ${message(e)}`);
		return;
	}
	switch (msg.type) {
		case "stream":
			void stream(msg);
			break;
		case "abort":
			controllers.get(msg.id)?.abort();
			break;
		default:
			console.error(`pi bridge: unknown request type ${msg.type}`);
	}
});
input.on("close", () => process.exit(0));
