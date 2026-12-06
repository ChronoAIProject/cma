const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
const { createHash } = require("node:crypto");
const {
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} = require("node:fs");
const { tmpdir } = require("node:os");
const { join } = require("node:path");
const { createInterface } = require("node:readline");
const { test } = require("node:test");
const { setImmediate: tick, setTimeout: delay } = require("node:timers/promises");
const { runInNewContext } = require("node:vm");
const { bridgePath } = require("./persist_conversations.cjs");
const {
  applyStartupFastPath,
  sourceSha256,
  withoutStartupFastPath,
} = require("./startup_fast_path.cjs");

const patchedSource = readFileSync(process.env.CMA_ACP_TEST_BRIDGE ?? bridgePath, "utf8");
const baseSource = withoutStartupFastPath(patchedSource);

test("startup fast path patch is pinned and reverses bit-for-bit", () => {
  assert.equal(createHash("sha256").update(baseSource).digest("hex"), sourceSha256);
  assert.equal(applyStartupFastPath(baseSource), patchedSource);
  assert.equal(withoutStartupFastPath(applyStartupFastPath(baseSource)), baseSource);
  assert.throws(() => applyStartupFastPath("unexpected"), /Unexpected ACP composition/);
  assert.throws(() => applyStartupFastPath(patchedSource), /Unexpected ACP composition/);
});

function buildClientClass(env) {
  const start = patchedSource.indexOf("  async resumeSession(request, onSubscribed) {");
  const closeStart = patchedSource.indexOf("  async closeSession(sessionId) {", start);
  const closeEnd = patchedSource.indexOf("\n  }", closeStart) + 4;
  const subStart = patchedSource.indexOf("  subscribeToSessionMetadata(sessionId, eventHandler) {");
  const subEnd = patchedSource.indexOf("\n  }", subStart) + 4;
  assert(start > 0 && closeStart > start && closeEnd > closeStart && subStart > 0 && subEnd > subStart);
  const body =
    patchedSource.slice(start, closeEnd) +
    "\n" +
    patchedSource.slice(subStart, subEnd);
  return runInNewContext("(class {" + body + "})", {
    process: { env },
    logger: { error() {}, warn() {}, info() {}, debug() {} },
    readAdditionalDirectories: (_cwd, dirs) => (Array.isArray(dirs) ? dirs : []),
  });
}

function makeClientFixture(env) {
  const Client = buildClientClass(env);
  const persist = Promise.withResolvers();
  const events = [];
  const handlers = new Map();
  const client = new Client();
  Object.assign(client, {
    refreshSkills: async (_cwd, extra) => {
      events.push(["skills", extra.length]);
    },
    createSessionConfig: async () => ({}),
    getModelProvider: () => "cma",
    getResumeModelProvider: async () => "cma",
    getCollaborationMode: () => "default",
    createModelId: () => "gpt-6",
    fetchAvailableModels: async () => [{ id: "gpt-6" }],
    enqueueSessionNotification: (_sid, fn) => fn(),
    clearSessionNotificationQueue: () => {},
    codexClient: {
      clearThreadHandlers: () => {},
      threadStart: async () => {
        events.push(["start"]);
        return { thread: { id: "thread-1" }, model: "gpt-6", modelProvider: "cma" };
      },
      threadResume: async () => {
        events.push(["resume"]);
        return { thread: { id: "thread-1" }, model: "gpt-6", modelProvider: "cma" };
      },
      threadRead: async () => ({ thread: { id: "thread-1" } }),
      threadUnsubscribe: async ({ threadId }) => {
        events.push(["unsubscribe", threadId]);
      },
      sendRequest: async (req) => {
        events.push(["send", req.method, req.params?.name]);
        return persist.promise;
      },
      onServerNotification: (sid, fn) => handlers.set(sid, fn),
    },
  });
  return { client, persist, events, handlers };
}

test("first fresh newSession skips redundant refreshSkills; later or extra-dir opens refresh", async () => {
  const f = makeClientFixture({});
  f.persist.resolve({});
  const req = { cwd: "/fixture", mcpServers: [] };
  await f.client.newSession(req);
  assert.deepEqual(
    f.events.filter(([k]) => k === "skills"),
    [],
    "first fresh newSession with empty additionalDirectories skips refreshSkills",
  );
  await f.client.newSession(req);
  assert.deepEqual(
    f.events.filter(([k]) => k === "skills"),
    [["skills", 0]],
    "second newSession refreshes skills",
  );

  const f2 = makeClientFixture({});
  f2.persist.resolve({});
  await f2.client.newSession({ cwd: "/fixture", mcpServers: [], additionalDirectories: ["/extra"] });
  assert.deepEqual(
    f2.events.filter(([k]) => k === "skills"),
    [["skills", 1]],
    "non-empty additionalDirectories still refreshes skills on first newSession",
  );

  const f3 = makeClientFixture({});
  await f3.client.loadSession({ cwd: "/fixture", sessionId: "thread-1", mcpServers: [] });
  assert.deepEqual(
    f3.events.filter(([k]) => k === "skills"),
    [["skills", 0]],
    "loadSession always refreshes skills",
  );
});

test("CMA_DEFER_EMPTY_PERSIST defers thread/name/set, awaits on closeSession, and suppresses one placeholder event", async () => {
  const f = makeClientFixture({ CMA_DEFER_EMPTY_PERSIST: "true" });
  const opened = await f.client.newSession({ cwd: "/fixture", mcpServers: [] });
  assert.equal(opened.sessionId, "thread-1");
  assert.deepEqual(
    f.events.filter(([k]) => k === "send"),
    [["send", "thread/name/set", "New Agent"]],
  );

  const received = [];
  f.client.subscribeToSessionMetadata("thread-1", (ev) => received.push(ev));
  const notify = f.handlers.get("thread-1");
  notify({ method: "thread/name/updated", params: { threadId: "thread-1", threadName: "New Agent" } });
  notify({ method: "thread/name/updated", params: { threadId: "thread-1", threadName: "User Title" } });
  assert.deepEqual(
    received.map((ev) => ev.params.threadName),
    ["User Title"],
    "only the single synthetic placeholder name update is suppressed",
  );

  let closed = false;
  const closing = f.client.closeSession("thread-1").then(() => {
    closed = true;
  });
  await tick();
  assert.equal(closed, false, "closeSession must wait for deferred empty persistence");
  f.persist.resolve({});
  await closing;
  assert.equal(closed, true);
  assert(f.events.some(([k, sid]) => k === "unsubscribe" && sid === "thread-1"));
});

function startBridge(directory, extraEnv = {}) {
  const child = spawn(
    process.env.CMA_ACP_TEST_BRIDGE ? process.execPath : "codex-acp",
    process.env.CMA_ACP_TEST_BRIDGE ? [process.env.CMA_ACP_TEST_BRIDGE] : [],
    {
      cwd: directory,
      env: {
        ...process.env,
        CODEX_HOME: directory,
        CODEX_PATH: process.env.CMA_CODEX_TEST_BINARY ?? "/usr/local/bin/codex",
        ...extraEnv,
      },
      detached: true,
      stdio: ["pipe", "pipe", "pipe"],
    },
  );
  const closed = new Promise((resolve) => child.once("close", resolve));
  const signalGroup = (signal) => {
    try {
      process.kill(-child.pid, signal);
    } catch (error) {
      if (error.code !== "ESRCH") throw error;
    }
  };
  child.stderr.resume();
  const pending = new Map();
  const notifications = [];
  let sequence = 0;
  const lines = createInterface({ input: child.stdout });
  lines.on("line", (line) => {
    const frame = JSON.parse(line);
    if (frame.id !== undefined && pending.has(frame.id)) pending.get(frame.id)(frame);
    else if (frame.method) notifications.push(frame);
  });
  return {
    notifications,
    async call(method, params) {
      const id = ++sequence;
      const result = new Promise((resolve) => pending.set(id, resolve));
      child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
      let timer;
      try {
        const frame = await Promise.race([
          result,
          new Promise((_, reject) => {
            timer = setTimeout(() => reject(new Error("Bridge deadline: " + method)), 20000);
          }),
        ]);
        assert.equal(frame.error, undefined, JSON.stringify(frame.error));
        return frame.result;
      } finally {
        clearTimeout(timer);
        pending.delete(id);
      }
    },
    async close() {
      lines.close();
      signalGroup("SIGTERM");
      const force = setTimeout(() => signalGroup("SIGKILL"), 1500);
      try {
        await closed;
      } finally {
        clearTimeout(force);
      }
    },
  };
}

function findSessionFiles(directory) {
  const sessions = join(directory, "sessions");
  try {
    return readdirSync(sessions, { recursive: true })
      .filter((p) => /\.jsonl$/.test(p))
      .map((p) => join(sessions, p));
  } catch {
    return [];
  }
}

test(
  "live deferred persist retains zero-turn conversation across restart and preserves open-completion proof",
  { timeout: 60000 },
  async () => {
    const directory = mkdtempSync(join(tmpdir(), "cma-startup-fast-path-"));
    writeFileSync(
      join(directory, "config.toml"),
      [
        'model = "gpt-5.6-sol"',
        'model_provider = "cma_test"',
        'web_search = "disabled"',
        "[model_providers.cma_test]",
        'name = "CMA Offline Test"',
        'base_url = "http://127.0.0.1:9/v1"',
        'wire_api = "responses"',
        "requires_openai_auth = false",
      ].join("\n"),
    );
    let bridge;
    try {
      bridge = startBridge(directory, {
        CMA_DEFER_EMPTY_PERSIST: "true",
        DISABLE_MCP_CONFIG_FILTERING: "true",
      });
      await bridge.call("initialize", { protocolVersion: 1, clientCapabilities: {} });
      const opened = await bridge.call("session/new", { cwd: directory, mcpServers: [] });
      assert.equal(typeof opened.sessionId, "string");
      assert.equal(opened._meta?.cma?.persistDeferred, true);

      // Wait for background empty conversation flush (mirrors SlotProcess::quiesce barrier).
      const deadline = Date.now() + 5000;
      let files = [];
      while (Date.now() < deadline) {
        files = findSessionFiles(directory);
        if (files.length === 1) {
          const firstLine = readFileSync(files[0], "utf8").split("\n")[0];
          try {
            if (JSON.parse(firstLine)?.payload?.id === opened.sessionId) break;
          } catch {}
        }
        await delay(15);
      }
      assert.equal(files.length, 1, "deferred empty conversation must flush rollout file");
      await delay(50);

      const placeholderTitles = bridge.notifications.filter(
        (n) =>
          n.method === "session/update" &&
          n.params?.update?.sessionUpdate === "session_info_update" &&
          n.params?.update?.title === "New Agent",
      );
      assert.equal(placeholderTitles.length, 0, "synthetic placeholder title must not emit session_info_update");

      await bridge.close();

      bridge = startBridge(directory, {
        CMA_DEFER_EMPTY_PERSIST: "true",
        DISABLE_MCP_CONFIG_FILTERING: "true",
      });
      await bridge.call("initialize", { protocolVersion: 1, clientCapabilities: {} });
      const loaded = await bridge.call("session/load", {
        sessionId: opened.sessionId,
        cwd: directory,
        mcpServers: [],
      });
      assert(loaded, "zero-turn deferred conversation must reload cleanly after restart");
      assert.equal(loaded._meta?.cma?.persistDeferred, undefined);
    } finally {
      await bridge?.close();
      rmSync(directory, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
    }
  },
);
