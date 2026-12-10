import { readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";

const write = process.stdout.write.bind(process.stdout);
for (const level of ["log", "info", "warn", "debug"]) console[level] = console.error;

const OPENROUTER_API = "https://openrouter.ai/api/v1";
const ANTHROPIC_USAGE_URL = "https://api.anthropic.com/api/oauth/usage";
const OPENAI_USAGE_URL = "https://chatgpt.com/backend-api/wham/usage";
const OPENAI_JWT_CLAIM = "https://api.openai.com/auth";
const OPENROUTER_CREDITS_URL = "https://openrouter.ai/api/v1/credits";
const USAGE_FILE = process.env.RAI_USAGE_FILE ?? "/rai/usage.json";
const HTTP_TIMEOUT_MS = 20_000;
const USAGE_MIN_REFRESH_MS = 20_000;
const USAGE_CACHE_FRESH_MS = 90_000;
const USAGE_FETCH_TIMEOUT_MS = 8_000;
const USAGE_BACKOFF_BASE_MS = 60_000;
const USAGE_BACKOFF_MAX_MS = 15 * 60_000;
const PERCENTILE = /^p\d+$/;

const price = (value) => {
	const n = Number(value ?? 0);
	return Number.isFinite(n) ? n * 1e6 : 0;
};

const DAYBREAK_PROGRAMS = new Set(["blue", "red"]);
const DAYBREAK_MODELS = [
	["openai-codex", "openai-codex-responses"],
	["openai", "openai-responses"],
];
const DAYBREAK_HINT = "If this account is not enrolled in Daybreak, run /daybreak off.";

const supportsDaybreak = (model) =>
	DAYBREAK_MODELS.some(([provider, api]) => model.provider === provider && model.api === api);

const PARTIAL_INTERVAL_MS = 16;
const SESSION_IDLE_MS = 30 * 60 * 1000;
const SESSION_SWEEP_MS = 60 * 1000;
const MODEL_REFRESH_TIMEOUT_MS = 30_000;

const send = (msg) => write(`${JSON.stringify(msg)}\n`);
const message = (e) => (e instanceof Error ? e.message : String(e));

let runtime;
let ModelRuntime;
let cleanupSessionResources;
let getSupportedThinkingLevels;
let initialModels;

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

	initialModels = await listModels();
	send({ type: "ready", models: initialModels });
} catch (e) {
	send({ type: "fatal", error: message(e) });
	process.exit(1);
}

async function listModels() {
	return (await runtime.getAvailable()).map((m) => ({
		provider: m.provider,
		api: m.api,
		model: m.id,
		context_window: m.contextWindow,
		thinking_levels: getSupportedThinkingLevels(m),
	}));
}

async function refreshModels() {
	const result = await runtime.refresh({ signal: AbortSignal.timeout(MODEL_REFRESH_TIMEOUT_MS) });
	for (const [provider, error] of result.errors) console.error(`pi refresh ${provider}: ${message(error)}`);
	if (result.aborted) console.error("pi refresh: timed out");
	const models = await listModels();
	if (JSON.stringify(models) !== JSON.stringify(initialModels)) send({ type: "models", models });
}

void refreshModels().catch((e) => console.error(`pi refresh: ${message(e)}`));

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

async function authHeaders() {
	try {
		const auth = await runtime.getAuth("openrouter");
		const key = auth?.auth?.apiKey;
		if (key) return { Authorization: `Bearer ${key}` };
	} catch (e) {
		console.error(`openrouter auth: ${message(e)}`);
	}
	return {};
}

async function getJson(path) {
	const response = await fetch(`${OPENROUTER_API}${path}`, {
		headers: await authHeaders(),
		signal: AbortSignal.timeout(HTTP_TIMEOUT_MS),
	});
	if (!response.ok) throw new Error(`${path} returned ${response.status}`);
	return response.json();
}

let zdrList;

function zdrEndpoints() {
	zdrList ??= getJson("/endpoints/zdr")
		.then((body) => {
			if (!Array.isArray(body?.data)) throw new Error("unexpected ZDR endpoint list shape");
			return body.data;
		})
		.catch((e) => {
			zdrList = undefined;
			throw e;
		});
	return zdrList;
}

async function listEndpoints({ id, model: key }) {
	try {
		const model = findModel(key);
		if (!model) throw new Error(`Unknown model '${key}'`);
		const path = model.id.split("/").map(encodeURIComponent).join("/");
		const endpoints = (await getJson(`/models/${path}/endpoints`))?.data?.endpoints;
		if (!Array.isArray(endpoints)) throw new Error("unexpected endpoint list shape");

		let zdr;
		try {
			const list = await zdrEndpoints();
			const canonical = endpoints.find((e) => typeof e.model_id === "string")?.model_id;
			zdr = new Set(
				list
					.filter((e) => !canonical || e.model_id === canonical)
					.map((e) => String(e.tag)),
			);
		} catch {
			zdr = undefined;
		}

		const rows = [];
		for (const endpoint of endpoints) {
			const params = Array.isArray(endpoint.supported_parameters) ? endpoint.supported_parameters : [];
			const tag = typeof endpoint.tag === "string" ? endpoint.tag : "";
			if (!params.includes("tools") || !tag) continue;
			const pricing = endpoint.pricing ?? {};
			const throughput = Object.entries(endpoint.throughput_last_30m ?? {})
				.filter(([level]) => PERCENTILE.test(level))
				.map(([level, value]) => {
					const tps = Number(value);
					return { level, tps: Number.isFinite(tps) && tps > 0 ? tps : null };
				})
				.sort((a, b) => Number(a.level.slice(1)) - Number(b.level.slice(1)));
			rows.push({
				tag,
				provider: typeof endpoint.provider_name === "string" ? endpoint.provider_name : tag,
				quant: String(endpoint.quantization ?? "unknown").toLowerCase(),
				zdr: zdr ? zdr.has(tag) : null,
				context: typeof endpoint.context_length === "number" ? endpoint.context_length : null,
				prompt: price(pricing.prompt),
				completion: price(pricing.completion),
				cache_read: price(pricing.input_cache_read),
				throughput,
			});
		}
		send({ type: "endpoints", id, rows });
	} catch (e) {
		send({ type: "failed", id, error: message(e) });
	}
}

function usageSourceFor(model) {
	if (!model) return undefined;
	const id = String(model.id ?? "").toLowerCase();
	const provider = String(model.provider ?? "").toLowerCase();
	if (provider === "anthropic") return "anthropic";
	if (provider === "openai-codex" || provider === "openai") return "openai";
	if (provider === "openrouter") return "openrouter";
	if (id.includes("claude")) return "anthropic";
	return undefined;
}

function jwtAccountId(token) {
	try {
		const payload = JSON.parse(Buffer.from(token.split(".")[1] ?? "", "base64url").toString("utf8"));
		const id = payload?.[OPENAI_JWT_CLAIM]?.chatgpt_account_id;
		return typeof id === "string" && id.length > 0 ? id : undefined;
	} catch {
		return undefined;
	}
}

function readUsageStore() {
	try {
		const parsed = JSON.parse(readFileSync(USAGE_FILE, "utf8"));
		return parsed && typeof parsed === "object" && !Array.isArray(parsed) ? parsed : {};
	} catch {
		return {};
	}
}

function saveUsage(source, data, fetchedAt) {
	try {
		const store = readUsageStore();
		store[source] = { data, fetchedAt };
		writeFileSync(USAGE_FILE, `${JSON.stringify(store, null, 2)}\n`);
	} catch {
		return;
	}
}

const usageState = new Map();

function usageStateFor(source) {
	let state = usageState.get(source);
	if (!state) {
		const cached = readUsageStore()[source];
		state = {
			data: cached?.data,
			fetchedAt: typeof cached?.fetchedAt === "number" ? cached.fetchedAt : 0,
			inFlight: undefined,
			backoffUntil: 0,
			backoffMs: USAGE_BACKOFF_BASE_MS,
		};
		usageState.set(source, state);
	}
	return state;
}

function adoptUsageCache(source) {
	const state = usageStateFor(source);
	const cached = readUsageStore()[source];
	if (cached && typeof cached.fetchedAt === "number" && cached.fetchedAt > state.fetchedAt) {
		state.data = cached.data;
		state.fetchedAt = cached.fetchedAt;
	}
	return state.fetchedAt > 0 && Date.now() - state.fetchedAt < USAGE_CACHE_FRESH_MS;
}

async function usageAuth(providerId) {
	try {
		const auth = await runtime.getAuth(providerId);
		if (auth?.source !== "OAuth") return undefined;
		const key = auth.auth?.apiKey;
		return typeof key === "string" && key.length > 0 ? key : undefined;
	} catch {
		return undefined;
	}
}

async function openRouterKey() {
	try {
		const auth = await runtime.getAuth("openrouter");
		const key = auth?.auth?.apiKey;
		return typeof key === "string" && key.length > 0 ? key : undefined;
	} catch {
		return undefined;
	}
}

async function usageJson(url, headers) {
	try {
		const response = await fetch(url, {
			headers,
			signal: AbortSignal.timeout(USAGE_FETCH_TIMEOUT_MS),
		});
		if (!response.ok) {
			if (response.status === 429) {
				const retryAfter = Number(response.headers.get("retry-after"));
				const retryAfterMs = Number.isFinite(retryAfter) && retryAfter > 0 ? retryAfter * 1000 : 0;
				return { kind: "rate_limited", retryAfterMs };
			}
			return { kind: "skip" };
		}
		return { kind: "ok", body: await response.json() };
	} catch {
		return { kind: "skip" };
	}
}

function anthropicWindow(window) {
	if (!window || typeof window.utilization !== "number") return undefined;
	const resetsAt = window.resets_at ? new Date(window.resets_at).getTime() : NaN;
	return {
		percent: window.utilization,
		resets_at: Number.isFinite(resetsAt) ? resetsAt : undefined,
	};
}

function openaiWindow(window) {
	if (!window || typeof window.used_percent !== "number") return undefined;
	const resetsAt = typeof window.reset_at === "number" && window.reset_at > 0 ? window.reset_at * 1000 : undefined;
	return { percent: window.used_percent, resets_at: resetsAt };
}

async function fetchUsage(source) {
	if (source === "anthropic") {
		const token = await usageAuth("anthropic");
		if (!token) return { kind: "skip" };
		const result = await usageJson(ANTHROPIC_USAGE_URL, {
			Authorization: `Bearer ${token}`,
			"anthropic-beta": "oauth-2025-04-20",
			"Content-Type": "application/json",
		});
		if (result.kind !== "ok") return result;
		return {
			kind: "ok",
			data: {
				primary: anthropicWindow(result.body?.five_hour),
				secondary: anthropicWindow(result.body?.seven_day),
			},
		};
	}
	if (source === "openai") {
		for (const providerId of ["openai-codex", "openai"]) {
			const token = await usageAuth(providerId);
			if (!token) continue;
			const accountId = jwtAccountId(token);
			if (!accountId) continue;
			const result = await usageJson(OPENAI_USAGE_URL, {
				Authorization: `Bearer ${token}`,
				"ChatGPT-Account-Id": accountId,
				"User-Agent": "codex-cli",
			});
			if (result.kind === "skip") continue;
			if (result.kind !== "ok") return result;
			const limit = result.body?.rate_limit;
			return {
				kind: "ok",
				data: {
					primary: openaiWindow(limit?.primary_window),
					secondary: openaiWindow(limit?.secondary_window),
				},
			};
		}
		return { kind: "skip" };
	}
	if (source === "openrouter") {
		const key = await openRouterKey();
		if (!key) return { kind: "skip" };
		const result = await usageJson(OPENROUTER_CREDITS_URL, {
			Authorization: `Bearer ${key}`,
			"Content-Type": "application/json",
		});
		if (result.kind !== "ok") return result;
		const totalCredits = result.body?.data?.total_credits;
		const totalUsage = result.body?.data?.total_usage;
		if (typeof totalCredits !== "number" || typeof totalUsage !== "number") return { kind: "skip" };
		return {
			kind: "ok",
			data: { credits: { total_credits: totalCredits, total_usage: totalUsage } },
		};
	}
	return { kind: "skip" };
}

async function requestUsage(modelKey) {
	const source = usageSourceFor(findModel(modelKey));
	if (!source) return undefined;
	const state = usageStateFor(source);
	if (state.inFlight) return state.inFlight;
	const now = Date.now();
	if (now < state.backoffUntil) {
		adoptUsageCache(source);
		return state.data;
	}
	if (adoptUsageCache(source)) return state.data;
	if (state.fetchedAt > 0 && now - state.fetchedAt < USAGE_MIN_REFRESH_MS) return state.data;
	state.inFlight = fetchUsage(source)
		.then((result) => {
			if (result.kind === "ok") {
				state.data = result.data;
				state.fetchedAt = Date.now();
				state.backoffMs = USAGE_BACKOFF_BASE_MS;
				saveUsage(source, result.data, state.fetchedAt);
			} else if (result.kind === "rate_limited") {
				const wait = Math.max(result.retryAfterMs, state.backoffMs);
				state.backoffUntil = Date.now() + wait;
				state.backoffMs = Math.min(state.backoffMs * 2, USAGE_BACKOFF_MAX_MS);
				adoptUsageCache(source);
			} else {
				adoptUsageCache(source);
			}
			return state.data;
		})
		.catch(() => {
			adoptUsageCache(source);
			return state.data;
		})
		.finally(() => {
			state.inFlight = undefined;
		});
	return state.inFlight;
}

async function usage({ id, model: key }) {
	try {
		const data = await requestUsage(key);
		const source = usageSourceFor(findModel(key));
		send({ type: "usage", id, model: key, source: source ?? null, usage: data ?? null });
	} catch {
		send({ type: "usage", id, model: key, source: null, usage: null });
	}
}

async function stream({ id, model: key, context, reasoning, sessionId, pin, daybreak }) {
	const model = findModel(key);
	if (!model) {
		send({ type: "failed", id, error: `Unknown model '${key}'` });
		return;
	}
	if (daybreak != null && !(DAYBREAK_PROGRAMS.has(daybreak) && supportsDaybreak(model))) {
		send({ type: "failed", id, error: `Daybreak '${daybreak}' is not available for '${key}'` });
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

	const options = {
		reasoning: reasoning === "off" ? undefined : reasoning,
		sessionId,
		signal: controller.signal,
	};
	if (model.provider === "openrouter") {
		options.headers = { "x-openrouter-metadata": "enabled" };
	}
	const routed = pin && model.api === "openai-completions";
	if (routed || daybreak) {
		options.onPayload = (payload) => {
			if (payload && typeof payload === "object") {
				if (routed) payload.provider = { only: [pin], allow_fallbacks: false };
				if (daybreak) payload.access_programs = { cyber: `daybreak_${daybreak}` };
			}
			return payload;
		};
	}
	const withHint = (error) => (daybreak ? `${error} ${DAYBREAK_HINT}` : error);

	try {
		const events = runtime.streamSimple(model, context, options);
		for await (const event of events) {
			if (event.partial) {
				latest = event.partial;
				timer ??= setTimeout(flush, PARTIAL_INTERVAL_MS);
			}
		}
		clearTimeout(timer);
		const result = await events.result();
		if (daybreak && result.stopReason === "error") {
			result.errorMessage = withHint(result.errorMessage ?? "Request failed.");
		}
		send({ type: "done", id, message: { ...result, thinkingLevel: reasoning, ...(daybreak && { daybreak }) } });
	} catch (e) {
		clearTimeout(timer);
		send({ type: "failed", id, error: withHint(message(e)) });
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
		case "endpoints":
			void listEndpoints(msg);
			break;
		case "usage":
			void usage(msg);
			break;
		default:
			console.error(`pi bridge: unknown request type ${msg.type}`);
	}
});
const shutdown = async () => {
	try {
		await runtime.settleCredentialWrites();
	} catch (e) {
		console.error(`pi credentials: ${message(e)}`);
	}
	process.exit(0);
};
input.on("close", shutdown);
process.on("SIGTERM", shutdown);
