import { randomUUID } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { createInterface } from "node:readline";

const write = process.stdout.write.bind(process.stdout);
for (const level of ["log", "info", "warn", "debug"]) console[level] = console.error;

const OPENROUTER_API = "https://openrouter.ai/api/v1";
const ANTHROPIC_USAGE_URL = "https://api.anthropic.com/api/oauth/usage";
const OPENAI_USAGE_URL = "https://chatgpt.com/backend-api/wham/usage";
const OPENAI_JWT_CLAIM = "https://api.openai.com/auth";
const OPENROUTER_CREDITS_URL = "https://openrouter.ai/api/v1/credits";
const USAGE_FILE = process.env.RAI_USAGE_FILE ?? "/rai/usage.json";
const DEVICE_FILE = process.env.RAI_DEVICE_FILE ?? "/rai/device.json";
const CREDENTIALS_TIMEOUT_MS = 15_000;
const HTTP_TIMEOUT_MS = 20_000;
const USAGE_MIN_REFRESH_MS = 20_000;
const USAGE_CACHE_FRESH_MS = 90_000;
const USAGE_FETCH_TIMEOUT_MS = 8_000;
const USAGE_BACKOFF_BASE_MS = 60_000;
const USAGE_BACKOFF_MAX_MS = 15 * 60_000;
const PERCENTILE = /^p(\d+)$/;

const price = (value) => {
	const n = Number(value ?? 0);
	return Number.isFinite(n) ? n * 1e6 : 0;
};

const DAYBREAK_HINT = "If this account is not enrolled in Daybreak, run /daybreak off.";

const PARTIAL_INTERVAL_MS = 16;
const SESSION_IDLE_MS = 30 * 60 * 1000;
const SESSION_SWEEP_MS = 60 * 1000;
const MODEL_REFRESH_TIMEOUT_MS = 30_000;

const send = (msg) => write(`${JSON.stringify(msg)}\n`);
const message = (e) => (e instanceof Error ? e.message : String(e));

let runtime;
let ModelRuntime;
let CredentialSynchronizationError;
let cleanupSessionResources;
let getSupportedThinkingLevels;

try {
	({ ModelRuntime, CredentialSynchronizationError } = await import("@earendil-works/pi-coding-agent"));
	({ cleanupSessionResources, getSupportedThinkingLevels } = await import("@earendil-works/pi-ai"));

	runtime = await ModelRuntime.create({
		authPath: "/rai/auth.json",
		modelsPath: "/rai/models.json",
		modelsStorePath: "/rai/models-store.json",
	});
	const error = runtime.getError();
	if (error) console.error(`pi models: ${error}`);

	send({ type: "ready", models: await listModels() });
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
		images: m.input.includes("image"),
	}));
}

async function refreshModels() {
	const result = await runtime.refresh({ signal: AbortSignal.timeout(MODEL_REFRESH_TIMEOUT_MS) });
	for (const [provider, error] of result.errors) console.error(`pi refresh ${provider}: ${message(error)}`);
	if (result.aborted) console.error("pi refresh: timed out");
	send({ type: "models", models: await listModels() });
}

void refreshModels().catch((e) => console.error(`pi refresh: ${message(e)}`));

const controllers = new Map();
const sessions = new Map();
const gates = new Map();

function claimGate(key) {
	const existing = gates.get(key);
	if (existing) return { leader: false, wait: existing.promise };
	let resolve;
	const promise = new Promise((r) => {
		resolve = r;
	});
	gates.set(key, { promise, resolve });
	return { leader: true };
}

function releaseGate(key) {
	const gate = gates.get(key);
	if (!gate) return;
	gates.delete(key);
	gate.resolve();
}

function waitForGate(gate, signal) {
	if (signal.aborted) return Promise.resolve();
	return new Promise((resolve) => {
		let done = false;
		const finish = () => {
			if (done) return;
			done = true;
			signal.removeEventListener("abort", finish);
			resolve();
		};
		signal.addEventListener("abort", finish, { once: true });
		gate.then(finish);
	});
}

function cacheVisibleOnStart(model) {
	if (model.api === "anthropic-messages") return true;
	return model.provider === "openrouter" && String(model.id).startsWith("anthropic/");
}

function findCacheControl(value) {
	if (!value || typeof value !== "object") return undefined;
	if (Array.isArray(value)) {
		for (const item of value) {
			const found = findCacheControl(item);
			if (found) return found;
		}
		return undefined;
	}
	if (value.cache_control && typeof value.cache_control === "object") return value.cache_control;
	for (const child of Object.values(value)) {
		const found = findCacheControl(child);
		if (found) return found;
	}
	return undefined;
}

function countCacheControl(value) {
	if (!value || typeof value !== "object") return 0;
	let count = 0;
	if (!Array.isArray(value) && value.cache_control && typeof value.cache_control === "object") count++;
	for (const child of Array.isArray(value) ? value : Object.values(value)) {
		count += countCacheControl(child);
	}
	return count;
}

function removeLastMessageCacheControl(payload) {
	const messages = payload.messages;
	if (!Array.isArray(messages) || messages.length === 0) return false;
	const content = messages[messages.length - 1]?.content;
	if (!Array.isArray(content)) return false;
	for (let i = content.length - 1; i >= 0; i--) {
		if (content[i]?.cache_control) {
			delete content[i].cache_control;
			return true;
		}
	}
	return false;
}

function applyCacheBreakpoint(payload, toolCallId) {
	if (!payload || typeof payload !== "object" || !toolCallId) return payload;
	const cacheControl = findCacheControl(payload);
	if (!cacheControl) return payload;
	let count = countCacheControl(payload);
	if (count >= 4 && removeLastMessageCacheControl(payload)) count--;
	if (count >= 4) return payload;
	const messages = payload.messages;
	if (!Array.isArray(messages)) return payload;
	for (const message of messages) {
		if (!message || typeof message !== "object") continue;
		const content = message.content;
		if (Array.isArray(content)) {
			for (const block of content) {
				if (block?.type === "tool_result" && block.tool_use_id === toolCallId) {
					if (!block.cache_control) block.cache_control = { ...cacheControl };
					return payload;
				}
			}
		}
		if (message.role === "tool" && message.tool_call_id === toolCallId) {
			if (typeof content === "string") {
				message.content = [{ type: "text", text: content, cache_control: { ...cacheControl } }];
			} else if (Array.isArray(content)) {
				for (let i = content.length - 1; i >= 0; i--) {
					if (content[i]?.type === "text") {
						content[i].cache_control = { ...cacheControl };
						break;
					}
				}
			}
			return payload;
		}
	}
	return payload;
}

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

async function apiKey(provider, { oauth = false } = {}) {
	try {
		const auth = await runtime.getAuth(provider);
		if (oauth && auth?.source !== "OAuth") return undefined;
		const key = auth?.auth?.apiKey;
		return typeof key === "string" && key.length > 0 ? key : undefined;
	} catch (e) {
		console.error(`${provider} auth: ${message(e)}`);
		return undefined;
	}
}

async function fetchJson(url, headers, timeoutMs) {
	try {
		const response = await fetch(url, { headers, signal: AbortSignal.timeout(timeoutMs) });
		if (response.ok) return { kind: "ok", body: await response.json() };
		if (response.status === 429) {
			const retryAfter = Number(response.headers.get("retry-after"));
			const retryAfterMs = Number.isFinite(retryAfter) && retryAfter > 0 ? retryAfter * 1000 : 0;
			return { kind: "rate_limited", retryAfterMs };
		}
		return { kind: "failed", error: `${url} returned ${response.status}` };
	} catch (e) {
		return { kind: "failed", error: message(e) };
	}
}

async function getJson(path) {
	const key = await apiKey("openrouter");
	const result = await fetchJson(
		`${OPENROUTER_API}${path}`,
		key ? { Authorization: `Bearer ${key}` } : {},
		HTTP_TIMEOUT_MS,
	);
	if (result.kind !== "ok") throw new Error(result.error ?? `${path} was rate limited`);
	return result.body;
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
			const throughput = Object.entries(endpoint.throughput_last_30m ?? {}).flatMap(([level, value]) => {
				const match = PERCENTILE.exec(level);
				if (!match) return [];
				const tps = Number(value);
				return [{ percentile: Number(match[1]), tps: Number.isFinite(tps) && tps > 0 ? tps : null }];
			});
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
		state = {
			data: undefined,
			fetchedAt: 0,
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

const usageJson = (url, headers) => fetchJson(url, headers, USAGE_FETCH_TIMEOUT_MS);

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
		const token = await apiKey("anthropic", { oauth: true });
		if (!token) return { kind: "failed" };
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
			const token = await apiKey(providerId, { oauth: true });
			if (!token) continue;
			const accountId = jwtAccountId(token);
			if (!accountId) continue;
			const result = await usageJson(OPENAI_USAGE_URL, {
				Authorization: `Bearer ${token}`,
				"ChatGPT-Account-Id": accountId,
				"User-Agent": "codex-cli",
			});
			if (result.kind === "failed") continue;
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
		return { kind: "failed" };
	}
	if (source === "openrouter") {
		const key = await apiKey("openrouter");
		if (!key) return { kind: "failed" };
		const result = await usageJson(OPENROUTER_CREDITS_URL, {
			Authorization: `Bearer ${key}`,
			"Content-Type": "application/json",
		});
		if (result.kind !== "ok") return result;
		const totalCredits = result.body?.data?.total_credits;
		const totalUsage = result.body?.data?.total_usage;
		if (typeof totalCredits !== "number" || typeof totalUsage !== "number") return { kind: "failed" };
		return {
			kind: "ok",
			data: { credits: { total_credits: totalCredits, total_usage: totalUsage } },
		};
	}
	return { kind: "failed" };
}

async function requestUsage(source) {
	const state = usageStateFor(source);
	if (state.inFlight) return state.inFlight;
	const now = Date.now();
	if (adoptUsageCache(source) || now < state.backoffUntil) return state.data;
	if (state.fetchedAt > 0 && now - state.fetchedAt < USAGE_MIN_REFRESH_MS) return state.data;
	state.inFlight = fetchUsage(source)
		.then((result) => {
			if (result.kind === "ok") {
				state.data = result.data;
				state.fetchedAt = Date.now();
				state.backoffMs = USAGE_BACKOFF_BASE_MS;
				saveUsage(source, result.data, state.fetchedAt);
			} else {
				if (result.kind === "rate_limited") {
					state.backoffUntil = Date.now() + Math.max(result.retryAfterMs, state.backoffMs);
					state.backoffMs = Math.min(state.backoffMs * 2, USAGE_BACKOFF_MAX_MS);
				}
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
	const source = usageSourceFor(findModel(key));
	let info = null;
	try {
		const data = source && (await requestUsage(source));
		if (data) info = { model: key, source, usage: data };
	} catch (e) {
		console.error(`usage: ${message(e)}`);
	}
	send({ type: "usage", id, info });
}

async function stream({
	id,
	model: key,
	context,
	reasoning,
	sessionId,
	pin,
	daybreak,
	forkTurn,
	cacheBreakpoint,
}) {
	const model = findModel(key);
	if (!model) {
		send({ type: "failed", id, error: `Unknown model '${key}'` });
		return;
	}

	const controller = new AbortController();
	controllers.set(id, controller);
	const gate = forkTurn ? claimGate(forkTurn) : undefined;
	const leaderKey = gate?.leader ? forkTurn : undefined;
	const waitGate = gate && !gate.leader ? gate.wait : undefined;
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
	options.onPayload = (payload) => {
		if (payload && typeof payload === "object") {
			if (pin) payload.provider = { only: [pin], allow_fallbacks: false };
			if (daybreak) payload.access_programs = { cyber: `daybreak_${daybreak}` };
			if (cacheBreakpoint) applyCacheBreakpoint(payload, cacheBreakpoint);
		}
		return payload;
	};
	const withHint = (error) => (daybreak ? `${error} ${DAYBREAK_HINT}` : error);

	let released = !leaderKey;
	const release = () => {
		if (released) return;
		released = true;
		releaseGate(leaderKey);
	};
	const releaseOnStart = leaderKey ? cacheVisibleOnStart(model) : false;
	try {
		if (waitGate) await waitForGate(waitGate, controller.signal);
		const events = runtime.streamSimple(model, context, options);
		for await (const event of events) {
			if (!released && releaseOnStart) release();
			if (event.partial) {
				latest = event.partial;
				timer ??= setTimeout(flush, PARTIAL_INTERVAL_MS);
			}
		}
		clearTimeout(timer);
		const result = await events.result();
		release();
		if (daybreak && result.stopReason === "error") {
			result.errorMessage = withHint(result.errorMessage ?? "Request failed.");
		}
		send({ type: "done", id, message: { ...result, thinkingLevel: reasoning, ...(daybreak && { daybreak }) } });
	} catch (e) {
		clearTimeout(timer);
		send({ type: "failed", id, error: withHint(message(e)) });
	} finally {
		if (leaderKey) releaseGate(leaderKey);
		controllers.delete(id);
		useSession(sessionId, -1);
	}
}

function deviceId() {
	let data = {};
	try {
		const parsed = JSON.parse(readFileSync(DEVICE_FILE, "utf8"));
		if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) data = parsed;
	} catch {}
	if (typeof data.deviceId === "string" && data.deviceId.length > 0) return data.deviceId;
	data.deviceId = randomUUID();
	writeFileSync(DEVICE_FILE, `${JSON.stringify(data, null, 2)}\n`);
	return data.deviceId;
}

function authStatus(provider) {
	const status = runtime.getProviderAuthStatus(provider.id);
	if (status.configured) return runtime.isUsingOAuth(provider.id) ? "oauth" : "api_key";
	return status.source === "stored" ? "unresolved" : null;
}

async function providers({ id }) {
	try {
		const stored = new Map(
			(await runtime.listCredentials({ signal: AbortSignal.timeout(CREDENTIALS_TIMEOUT_MS) })).map((c) => [
				c.providerId,
				c.type,
			]),
		);
		const rows = runtime
			.getProviders()
			.map((provider) => ({
				id: provider.id,
				name: provider.name ?? provider.id,
				oauth: provider.auth.oauth ? (provider.auth.oauth.loginLabel ?? provider.auth.oauth.name) : null,
				api_key: provider.auth.apiKey?.login ? provider.auth.apiKey.name : null,
				status: authStatus(provider),
				stored: stored.get(provider.id) ?? null,
			}))
			.filter((p) => p.oauth || p.api_key || p.stored);
		for (const [providerId, type] of stored) {
			if (!rows.some((p) => p.id === providerId)) {
				rows.push({ id: providerId, name: providerId, oauth: null, api_key: null, status: "unresolved", stored: type });
			}
		}
		rows.sort((a, b) => a.name.localeCompare(b.name));
		send({ type: "providers", id, providers: rows });
	} catch (e) {
		send({ type: "failed", id, error: message(e) });
	}
}

const prompts = new Map();

function promptPayload(prompt) {
	switch (prompt.type) {
		case "select":
			return {
				type: "select",
				message: prompt.message,
				options: prompt.options.map((o) => ({ id: o.id, label: o.label, description: o.description ?? null })),
				default: prompt.default ?? null,
			};
		case "text":
		case "secret":
		case "manual_code":
			return { type: prompt.type, message: prompt.message, placeholder: prompt.placeholder ?? null };
		default:
			return { type: "text", message: prompt.message ?? "", placeholder: null };
	}
}

function eventPayload(event) {
	switch (event.type) {
		case "auth_url":
			return { type: "auth_url", url: event.url, instructions: event.instructions ?? null };
		case "device_code":
			return { type: "device_code", user_code: event.userCode, verification_uri: event.verificationUri };
		case "info":
			return {
				type: "info",
				message: event.message,
				links: (event.links ?? []).map((l) => ({ url: l.url, label: l.label ?? null })),
			};
		default:
			return { type: "progress", message: event.message ?? "" };
	}
}

let nextPrompt = 1;

function askPrompt(id, signal, prompt) {
	return new Promise((resolve, reject) => {
		const promptId = nextPrompt++;
		const cleanup = () => {
			prompts.delete(promptId);
			signal.removeEventListener("abort", onAbort);
			prompt.signal?.removeEventListener("abort", onClosed);
		};
		const onAbort = () => {
			cleanup();
			reject(new Error("Login cancelled"));
		};
		const onClosed = () => {
			cleanup();
			send({ type: "auth_prompt_closed", id, prompt: promptId });
			reject(new Error("Login cancelled"));
		};
		if (signal.aborted) return onAbort();
		if (prompt.signal?.aborted) return onClosed();
		signal.addEventListener("abort", onAbort, { once: true });
		prompt.signal?.addEventListener("abort", onClosed, { once: true });
		prompts.set(promptId, {
			login: id,
			resolve: (value) => {
				cleanup();
				resolve(value);
			},
		});
		send({ type: "auth_prompt", id, prompt: promptId, request: promptPayload(prompt) });
	});
}

function answer({ id, prompt, value }) {
	const pending = prompts.get(prompt);
	if (pending && pending.login === id) pending.resolve(String(value ?? ""));
}

async function refreshProvider(providerId) {
	try {
		const result = await runtime.refresh({
			providers: [providerId],
			signal: AbortSignal.timeout(MODEL_REFRESH_TIMEOUT_MS),
		});
		for (const [provider, error] of result.errors) console.error(`pi refresh ${provider}: ${message(error)}`);
	} catch (e) {
		console.error(`pi refresh ${providerId}: ${message(e)}`);
	}
	send({ type: "models", models: await listModels() });
}

function syncError(e, done) {
	return e instanceof CredentialSynchronizationError
		? `${done}, but local model state could not be synchronized: ${message(e)}`
		: message(e);
}

async function login({ id, provider, method }) {
	const controller = new AbortController();
	controllers.set(id, controller);
	const signal = controller.signal;
	try {
		await runtime.login(
			provider,
			method,
			{
				signal,
				prompt: (prompt) => askPrompt(id, signal, prompt),
				notify: (event) => send({ type: "auth_event", id, event: eventPayload(event) }),
			},
			{ getDeviceId: deviceId },
		);
		const models = await listModels();
		send({ type: "models", models });
		send({ type: "auth_done", id, models });
		void refreshProvider(provider);
	} catch (e) {
		const error = signal.aborted ? "Login cancelled" : syncError(e, `Logged in to ${provider}`);
		send({ type: "failed", id, error });
	} finally {
		controllers.delete(id);
	}
}

async function logout({ id, provider }) {
	try {
		await runtime.logout(provider, { signal: AbortSignal.timeout(CREDENTIALS_TIMEOUT_MS) });
		const models = await listModels();
		send({ type: "models", models });
		send({ type: "auth_done", id, models });
	} catch (e) {
		send({ type: "failed", id, error: syncError(e, `Logged out of ${provider}`) });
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
		case "providers":
			void providers(msg);
			break;
		case "login":
			void login(msg);
			break;
		case "auth_answer":
			answer(msg);
			break;
		case "logout":
			void logout(msg);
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
