const assert = require("node:assert/strict");
const { spawn, execFileSync } = require("node:child_process");
const { createHash } = require("node:crypto");
const { mkdtempSync, readFileSync, readlinkSync, rmSync, writeFileSync } = require("node:fs");
const { createServer } = require("node:http");
const { tmpdir } = require("node:os");
const { join } = require("node:path");
const { createInterface } = require("node:readline");
const { test } = require("node:test");
const { setTimeout: delay } = require("node:timers/promises");
const { nativeProcessIdentity } = require("./native_process_identity.cjs");
const { createCancelObservation } = require("./cancel_observation.cjs");

const partial = "One partial model response.";
const bridge = process.env.CMA_ACP_TEST_BRIDGE ??
  "/usr/local/lib/node_modules/@agentclientprotocol/codex-acp/dist/index.js";
const binary = process.env.CMA_CODEX_TEST_BINARY ?? "/usr/local/bin/codex";

function dispatchKey(conversation, turn) {
  const bytes = Buffer.from(conversation);
  const integer = value => {
    const buffer = Buffer.alloc(8);
    buffer.writeBigUInt64BE(BigInt(value));
    return buffer;
  };
  return "cma-prompt-v1-" + createHash("sha256")
    .update("cma-native-prompt-v1\0")
    .update(integer(bytes.length))
    .update(bytes)
    .update(integer(1))
    .update(integer(turn))
    .digest("hex");
}

function assertInstalledProducer(bridgePid) {
  const expected = {
    path: process.env.CMA_CODEX_TEST_NATIVE_BINARY,
    sha256: process.env.CMA_CODEX_TEST_NATIVE_SHA256,
  };
  assert.match(expected.sha256, /^[a-f0-9]{64}$/);
  assert.equal(createHash("sha256").update(readFileSync(expected.path)).digest("hex"), expected.sha256);
  const processes = execFileSync("ps", ["-eo", "pid=,ppid="], { encoding: "utf8" })
    .trim().split("\n").map(line => line.trim().split(/\s+/).map(Number));
  const descendants = [bridgePid];
  for (let i = 0; i < descendants.length; i++) {
    descendants.push(...processes.filter(([, parent]) => parent === descendants[i]).map(([pid]) => pid));
  }
  const matches = descendants.slice(1).filter(pid => {
    try {
      const executable = readlinkSync("/proc/" + pid + "/exe");
      if (executable === expected.path) return true;
      // Match the existing emulation fixture's exact argv and digest check.
      return executable === "/run/rosetta/rosetta" &&
        nativeProcessIdentity(pid, executable, expected);
    } catch (error) {
      if (error.code === "ENOENT") return false;
      throw error;
    }
  });
  assert.equal(matches.length, 1, "ACP must launch the installed pinned native producer");
}

async function modelFixture() {
  const state = { dispatches: 0, error: null };
  const server = createServer(async (request, response) => {
    try {
      if (request.method === "GET" && request.url === "/v1/models") {
        response.writeHead(200, { "content-type": "application/json" });
        response.end(JSON.stringify({ data: [], models: [] }));
        return;
      }
      assert.equal(request.method, "POST");
      assert.equal(request.url, "/v1/responses");
      for await (const chunk of request) void chunk;
      const dispatch = ++state.dispatches;
      response.writeHead(200, { "content-type": "text/event-stream" });
      const send = event => response.write("data: " + JSON.stringify(event) + "\n\n");
      send({ type: "response.created", response: {
        id: "fixture-response-" + dispatch, status: "in_progress", output: [],
      } });
      send({ type: "response.output_item.added", output_index: 0, item: {
        id: "fixture-message-" + dispatch, type: "message", role: "assistant",
        status: "in_progress", content: [],
      } });
      send({ type: "response.content_part.added", output_index: 0, content_index: 0,
        part: { type: "output_text", text: "", annotations: [] } });
      // Deliver partial output asynchronously and leave the provider turn open.
      await delay(100);
      if (!response.destroyed) send({ type: "response.output_text.delta", output_index: 0,
        content_index: 0, item_id: "fixture-message-" + dispatch, delta: partial });
    } catch (error) {
      state.error = error;
      response.destroy();
    }
  });
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  return {
    state,
    origin: "http://127.0.0.1:" + server.address().port,
    async close() {
      server.closeAllConnections();
      await new Promise(resolve => server.close(resolve));
      if (state.error) throw state.error;
    },
  };
}

async function exercise({ sealed, enabled = sealed, capture, nativeBinary = binary, observeCancel = false }) {
  const directory = mkdtempSync(join(tmpdir(), "cma-stop-seal-"));
  const model = await modelFixture();
  let child, reader, diagnostics;
  try {
    writeFileSync(join(directory, "config.toml"), [
      'model="gpt-6"', 'model_provider="fixture"', 'web_search="disabled"',
      'approval_policy="never"', '[model_providers.fixture]',
      'name="Local fixture"', 'base_url="' + model.origin + '/v1"',
      'wire_api="responses"', 'requires_openai_auth=false',
    ].join("\n"));
    child = spawn(process.execPath, [bridge], {
      cwd: directory, detached: true, stdio: ["pipe", "pipe", "pipe"],
      env: {
        PATH: process.env.PATH, CODEX_HOME: directory, CODEX_PATH: nativeBinary,
        CHRONO_CODEX_EXACT_TURN_STOP_V1: enabled ? "1" : "0",
        CHRONO_CODEX_EXACT_TURN_SEAL_V1: enabled ? "1" : "0",
        ...(observeCancel ? { CHRONO_TERMINAL_OBSERVATION_ENABLED: "true" } : {}),
      },
    });
    reader = createInterface({ input: child.stdout });
    const frames = [];
    reader.on("line", raw => frames.push({ raw, value: JSON.parse(raw) }));
    diagnostics = createInterface({ input: child.stderr });
    const observations = [];
    diagnostics.on("line", line => {
      if (line.startsWith("cma-cancel-observation-v1 ")) observations.push(line.split(" ").slice(1));
    });
    const send = frame => child.stdin.write(JSON.stringify({ jsonrpc: "2.0", ...frame }) + "\n");
    async function waitFor(predicate, start = 0) {
      const deadline = Date.now() + 12000;
      for (;;) {
        const index = frames.findIndex(({ value }, index) => index >= start && predicate(value));
        if (index >= 0) return index;
        assert.ok(child.exitCode === null && child.signalCode === null, "ACP exited unexpectedly");
        assert.ok(Date.now() < deadline, "Timed out waiting for the ACP fixture");
        await delay(25);
      }
    }
    async function call(id, method, params) {
      send({ id, method, params });
      const response = frames[await waitFor(value => value.id === id)].value;
      assert.equal(response.error, undefined);
      return response.result;
    }
    await call(1, "initialize", { protocolVersion: 1, clientCapabilities: {} });
    const { sessionId } = await call(2, "session/new", { cwd: directory, mcpServers: [] });
    const dispatch = dispatchKey(sessionId, 8);
    const prompt = [{ type: "text", text: "Reply once" }];
    send({ id: dispatch, method: "session/prompt", params: { sessionId, prompt } });
    const output = value => value.params?.update?.content?.text === partial;
    const first = await waitFor(output);
    if (sealed) assertInstalledProducer(child.pid);

    const receipt = "d".repeat(32);
    send({ method: "cma/codex/stop-exact-turn", params: {
      sessionId, dispatchKey: dispatchKey(sessionId, 9), receipt: "e".repeat(32),
    } });
    send({ method: "cma/codex/stop-exact-turn", params: {
      sessionId, dispatchKey: dispatch, receipt,
    } });
    const markerMethod = "cma/codex/turn-stop-fence";
    if (sealed) {
      const fenceIndex = await waitFor(value => value.method === markerMethod);
      assert.ok(first < fenceIndex);
      const fence = frames[fenceIndex].value.params;
      assert.equal(fence.threadId, sessionId);
      assert.equal(fence.dispatchKey, dispatch);
      assert.equal(fence.dispatchSequence, 1);
      assert.equal(fence.receipt, receipt);
      assert.equal(frames.filter(({ value }) => value.id === dispatch).length, 0);
      if (capture) {
        const before = frames.slice(0, fenceIndex).map(({ raw }) => raw);
        writeFileSync(capture, JSON.stringify({
          conversation: sessionId, dispatch, before, marker: frames[fenceIndex].raw,
          last_payload_sha256: createHash("sha256").update(before.at(-1)).digest("hex"),
        }) + "\n", { mode: 0o600, flag: "wx" });
      }
      const successor = dispatchKey(sessionId, 10);
      send({ id: successor, method: "session/prompt", params: { sessionId, prompt } });
      await waitFor(output, fenceIndex + 1);
      send({ method: "session/cancel", params: { sessionId } });
      const result = frames[await waitFor(value => value.id === successor)].value;
      assert.equal(result.result?.stopReason, "cancelled");
      assert.equal(model.state.dispatches, 2);
      assert.equal(frames.filter(({ value }) => value.method === markerMethod).length, 1);
      assert.equal(frames.filter(({ value }) => value.id === dispatch).length, 0);
    } else {
      // A disabled feature or an unsupported producer preserves ordinary cancellation.
      send({ method: "session/cancel", params: { sessionId } });
      const result = frames[await waitFor(value => value.id === dispatch)].value;
      assert.equal(result.result?.stopReason, "cancelled");
      assert.equal(model.state.dispatches, 1);
      assert.equal(frames.filter(({ value }) => value.method === markerMethod).length, 0);
      assertCancelObservations(observations, dispatch, sessionId, observeCancel);
    }
  } finally {
    reader?.close();
    diagnostics?.close();
    if (child && child.exitCode === null && child.signalCode === null) {
      const exited = new Promise(resolve => child.once("exit", resolve));
      process.kill(-child.pid, "SIGKILL");
      await exited;
    }
    await model.close();
    rmSync(directory, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
  }
}

function assertCancelObservations(observations, dispatch, sessionId, enabled) {
  if (!enabled) {
    assert.deepEqual(observations, []);
    return;
  }
  const fingerprint = (domain, identity) => {
    const length = Buffer.alloc(8);
    length.writeBigUInt64BE(BigInt(identity.length));
    return createHash("sha256").update(domain).update(length)
      .update(identity).update(Buffer.alloc(8)).digest("hex");
  };
  const correlation = fingerprint("cma-terminal-prompt-v1", dispatch);
  const session = fingerprint("cma-terminal-cancel-session-v1", sessionId);
  const stages = new Map();
  for (const [generation, elapsed, observed, cancelSession, stage, outcome, extra] of observations) {
    assert.match(generation, /^[a-f0-9-]{36}$/);
    assert.equal(generation, observations[0][0]);
    assert.match(elapsed, /^\d+$/);
    assert.equal(observed, correlation);
    assert.equal(cancelSession, session);
    assert.equal(extra, undefined);
    assert(!stages.has(stage));
    stages.set(stage, { elapsed: BigInt(elapsed), outcome });
  }
  assert.equal(stages.size, 5);
  assert.equal(stages.get("acp_cancel_received").outcome, "ok");
  assert.equal(stages.get("native_interrupt_sent").outcome, "ok");
  assert.equal(stages.get("native_interrupt_result").outcome, "ok");
  assert.equal(stages.get("native_terminal_observed").outcome, "interrupted");
  assert.equal(stages.get("acp_notifications_drained").outcome, "ok");
  assert(stages.get("acp_cancel_received").elapsed <= stages.get("native_interrupt_sent").elapsed);
  assert(stages.get("native_terminal_observed").elapsed <= stages.get("acp_notifications_drained").elapsed);
}

test("unverified native target and capacity exhaustion are explicit", () => {
  const rows = [];
  const observer = createCancelObservation(true, createHash, () => "fixture-generation", line => rows.push(line));
  const session = "fixture-session";
  const dispatch = dispatchKey(session, 8);
  const active = { currentTurn: { turnId: "fixture-turn" } };
  observer.track(active, dispatch, session);
  const observation = observer.receive(active, session);
  observer.interruptSent(observation, "different-turn");
  const [correlation, cancelSession, stage, result] = rows[1].trim().split(" ").slice(3);
  assert.equal(correlation, cancelSession);
  assert.equal(stage, "native_interrupt_sent");
  assert.equal(result, "target_unverified");
  for (let count = 0; count < 8200; count++) observer.receive(undefined, session);
  assert.equal(rows.length, 8192);
  assert.match(rows[2], /acp_cancel_received target_unverified\n$/);
  assert.match(rows.at(-1), /- - truncated ok\n$/);
  assert(!rows.join("").includes(session));
  assert(!rows.join("").includes(dispatch));
});

test("cancel observation writes only known outcomes and tolerates a closed sink", () => {
  const rows = [];
  const session = "fixture-session";
  const dispatch = dispatchKey(session, 8);
  const active = { currentTurn: { turnId: "fixture-turn" } };
  const observer = createCancelObservation(true, createHash, () => "fixture-generation", line => rows.push(line));
  observer.track(active, "unscoped", session);
  observer.terminal(active, "no-binding");
  assert.equal(rows.length, 0);
  observer.track(active, dispatch, session);
  const observation = observer.receive(active, session);
  observer.interruptSent(observation, active.currentTurn.turnId);
  observer.interrupt(observation, "ok");
  observer.terminal(active, "sensitive-output");
  observer.drained(active);
  assert.deepEqual(rows.map(line => line.trim().split(" ").slice(5)), [
    ["acp_cancel_received", "ok"], ["native_interrupt_sent", "ok"], ["native_interrupt_result", "ok"],
    ["native_terminal_observed", "other"], ["acp_notifications_drained", "ok"],
  ]);

  const closed = createCancelObservation(true, createHash, () => "fixture-generation", () => {
    throw new Error("closed fixture");
  });
  assert.doesNotThrow(() => closed.receive(undefined, session));
  const disabled = createCancelObservation(false);
  disabled.track(active, dispatch, session);
  assert.equal(disabled.receive(active, session), undefined);
});

test("packaged producer seals the exact dispatched turn and admits its successor",
  { timeout: 45000 }, () => exercise({ sealed: true, capture: process.env.CMA_NATIVE_STOP_TRACE }));
test("disabled administrative stop preserves ordinary cancellation",
  { timeout: 45000 }, () => exercise({ sealed: false }));
test("ordinary cancellation emits exact native and drain phases when diagnostics are enabled",
  { timeout: 45000 }, () => exercise({ sealed: false, observeCancel: true }));
if (process.env.CMA_CODEX_TEST_LEGACY_BINARY) {
  test("unqualified producer with the feature enabled emits no seal",
    { timeout: 45000 }, () => exercise({
      sealed: false, enabled: true, nativeBinary: process.env.CMA_CODEX_TEST_LEGACY_BINARY,
    }));
}
