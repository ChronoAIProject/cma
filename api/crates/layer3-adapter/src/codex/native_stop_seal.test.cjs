const assert = require("node:assert/strict");
const { spawn, execFileSync } = require("node:child_process");
const { createHash, randomBytes } = require("node:crypto");
const { existsSync, mkdirSync, mkdtempSync, readFileSync, readlinkSync, rmSync, writeFileSync } = require("node:fs");
const { createServer } = require("node:http");
const { tmpdir } = require("node:os");
const { join } = require("node:path");
const { createInterface } = require("node:readline");
const { test } = require("node:test");
const { setTimeout: delay } = require("node:timers/promises");
const { nativeProcessIdentity } = require("./native_process_identity.cjs");
const { bridgePath, bridgeCommand, stop } = require("./native_tools_fixture.cjs");
const { operationId, supervisorFixture } = require("./supervisor_fixture.cjs");

const partial = "One partial model response.";
const bridge = process.env.CMA_ACP_TEST_BRIDGE ?? bridgePath;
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

function assertInstalledProducer(processRoot) {
  const expected = {
    path: process.env.CMA_CODEX_TEST_NATIVE_BINARY,
    sha256: process.env.CMA_CODEX_TEST_NATIVE_SHA256,
  };
  assert.match(expected.sha256, /^[a-f0-9]{64}$/);
  assert.equal(createHash("sha256").update(readFileSync(expected.path)).digest("hex"), expected.sha256);
  const processes = execFileSync("ps", ["-eo", "pid=,ppid="], { encoding: "utf8" })
    .trim().split("\n").map(line => line.trim().split(/\s+/).map(Number));
  const descendants = [processRoot];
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

async function exercise({ sealed, enabled = sealed, capture, nativeBinary = binary }) {
  const directory = mkdtempSync(join(tmpdir(), "cma-stop-seal-"));
  const model = await modelFixture();
  let child, reader;
  try {
    writeFileSync(join(directory, "config.toml"), [
      'model="gpt-6"', 'model_provider="fixture"', 'web_search="disabled"',
      'approval_policy="never"', '[model_providers.fixture]',
      'name="Local fixture"', 'base_url="' + model.origin + '/v1"',
      'wire_api="responses"', 'requires_openai_auth=false',
    ].join("\n"));
    const [exec, args] = bridgeCommand(bridge);
    child = spawn(exec, args, {
      cwd: directory, detached: true, stdio: ["pipe", "pipe", "inherit"],
      env: {
        PATH: process.env.PATH, CODEX_HOME: directory, CODEX_PATH: nativeBinary,
        CHRONO_CODEX_EXACT_TURN_STOP_V1: enabled ? "1" : "0",
        CHRONO_CODEX_EXACT_TURN_SEAL_V1: enabled ? "1" : "0",
      },
    });
    reader = createInterface({ input: child.stdout });
    const frames = [];
    reader.on("line", raw => frames.push({ raw, value: JSON.parse(raw) }));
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

    const receipt = "d".repeat(64);
    send({ method: "cma/codex/stop-exact-turn", params: {
      sessionId, dispatchKey: dispatchKey(sessionId, 9), receipt: "e".repeat(64),
    } });
    send({ method: "cma/codex/stop-exact-turn", params: {
      sessionId, dispatchKey: dispatch, receipt: receipt.slice(0, 32),
    } });
    for (let attempt = 0; attempt < 2; attempt++) {
      send({ method: "cma/codex/stop-exact-turn", params: {
        sessionId, dispatchKey: dispatch, receipt,
      } });
    }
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
      // Only the exact notification can interrupt the native prompt in this case.
      const result = frames[await waitFor(value => value.id === dispatch)].value;
      assert.equal(result.result?.stopReason, "cancelled");
      assert.equal(model.state.dispatches, 1);
      assert.equal(frames.filter(({ value }) => value.method === markerMethod).length, 0);
    }
  } finally {
    reader?.close();
    if (child && child.exitCode === null && child.signalCode === null) {
      const exited = new Promise(resolve => child.once("exit", resolve));
      process.kill(-child.pid, "SIGKILL");
      await exited;
    }
    await model.close();
    rmSync(directory, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
  }
}

test("packaged producer seals the exact dispatched turn and admits its successor",
  { timeout: 45000 }, () => exercise({ sealed: true, capture: process.env.CMA_NATIVE_STOP_TRACE }));
test("disabled administrative stop preserves ordinary cancellation",
  { timeout: 45000 }, () => exercise({ sealed: false }));
if (process.env.CMA_CODEX_TEST_LEGACY_BINARY) {
  test("unqualified producer with the feature enabled emits no seal",
    { timeout: 45000 }, () => exercise({
      sealed: false, enabled: true, nativeBinary: process.env.CMA_CODEX_TEST_LEGACY_BINARY,
    }));
}

async function sequentialModel() {
  const state = { commands: [], error: null, successorStarted: false };
  let releaseSuccessor;
  const successorGate = new Promise(resolve => { releaseSuccessor = resolve; });
  const server = createServer(async (request, response) => {
    try {
      if (request.method === "GET" && request.url === "/v1/models") {
        response.writeHead(200, { "content-type": "application/json" });
        response.end(JSON.stringify({ data: [], models: [] }));
        return;
      }
      assert.equal(request.method, "POST");
      assert.equal(request.url, "/v1/responses");
      let body = "";
      for await (const chunk of request) {
        body += chunk;
        assert(body.length <= 2 * 1048576);
      }
      const value = JSON.parse(body);
      const user = value.input.filter(item => item.role === "user").at(-1);
      const isSuccessor = JSON.stringify(user ?? {}).includes("Successor prompt");
      const round = state.commands.length + 1;
      let item;
      if (isSuccessor) {
        state.successorStarted = true;
        await successorGate;
        item = { id: "stop_successor", type: "message", role: "assistant", status: "completed",
          content: [{ type: "output_text", text: "Successor answered.", annotations: [] }] };
      } else {
        const commands = [
          "printf 'first\\n' >> stop-work.log",
          "echo $$ > stop-tool.pid; printf 'active\\n' >> stop-work.log; sleep 30; printf 'late\\n' >> stop-work.log",
          "printf 'unexpected\\n' >> stop-work.log",
        ];
        assert(round <= commands.length, "the cancelled prompt continued dispatching");
        state.commands.push(commands[round - 1]);
        const command = { cmd: commands[round - 1], yield_time_ms: 10000, max_output_tokens: 1000 };
        const tools = value.tools ?? value.input.filter(item => item.type === "additional_tools").flatMap(item => item.tools);
        const codeMode = tools.some(item => item.name === "functions" && item.tools?.some(tool => tool.name === "exec"));
        const identity = { id: "fc_stop_" + round, call_id: "call_stop_" + round, status: "completed" };
        if (codeMode) {
          item = { ...identity, type: "custom_tool_call", namespace: "functions", name: "exec",
            input: "text(await tools.exec_command(" + JSON.stringify(command) + "));" };
        } else {
          assert(tools.some(item => item.name === "exec_command"));
          item = { ...identity, type: "function_call", name: "exec_command", arguments: JSON.stringify(command) };
        }
      }
      const id = isSuccessor ? "resp_stop_successor" : "resp_stop_" + round;
      response.writeHead(200, { "content-type": "text/event-stream" });
      const send = event => response.write("data: " + JSON.stringify(event) + "\n\n");
      send({ type: "response.created", response: { id, status: "in_progress", output: [] } });
      send({ type: "response.output_item.added", output_index: 0, item: { ...item, status: "in_progress" } });
      send({ type: "response.output_item.done", output_index: 0, item });
      send({ type: "response.completed", response: { id, status: "completed", output: [item],
        usage: { input_tokens: 1, output_tokens: 1, total_tokens: 2 } } });
      response.end();
    } catch (error) {
      state.error = error;
      response.destroy();
    }
  });
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  return {
    state, origin: "http://127.0.0.1:" + server.address().port, releaseSuccessor,
    async close() {
      releaseSuccessor();
      server.closeAllConnections();
      await new Promise(resolve => server.close(resolve));
      if (state.error) throw state.error;
    },
  };
}

test("Runtime HTTP stops the pinned producer without native sealing and keeps the next prompt live",
  { timeout: 90000 }, async () => {
    const directory = mkdtempSync(join(tmpdir(), "cma-runtime-exact-stop-"));
    const home = join(directory, "runtime");
    mkdirSync(home);
    const model = await sequentialModel();
    const origin = "http://127.0.0.1:19412";
    const sandbox = "exact-stop-fixture";
    const slot = "stop-agent";
    const owner = { protocol: 1, agent_id: slot, instance_id: "stop-fixture-manager", epoch: 1 };
    const control = { "x-cma-runtime-token": randomBytes(32).toString("hex") };
    const ownership = { ...control, "x-cma-manager-ownership": Buffer.from(JSON.stringify(owner)).toString("base64url") };
    const supervisor = supervisorFixture(origin, sandbox, control);
    const frames = [];
    let runtime, socket, socketReady, socketFailure;
    let runtimeLog = "";
    async function waitFor(read, description) {
      const deadline = Date.now() + 12000;
      for (;;) {
        if (model.state.error) throw model.state.error;
        if (socketFailure) throw socketFailure;
        const value = read();
        if (value) return value;
        assert(Date.now() < deadline, description + "\n" + runtimeLog.slice(-3500));
        await delay(25);
      }
    }
    function attach(query) {
      socketReady = null;
      socket = new WebSocket(origin.replace("http:", "ws:") +
        "/runtime/agents/" + slot + "/conversation?" + query, { headers: ownership });
      socket.binaryType = "arraybuffer";
      socket.addEventListener("error", event => { socketFailure = event.error ?? new Error(event.message); });
      socket.addEventListener("message", ({ data }) => {
        if (typeof data === "string") { socketReady = JSON.parse(data); return; }
        const output = Buffer.from(data);
        if (output[0] !== 4) {
          socketFailure = new Error("Unexpected Runtime conversation lane " + output[0]);
          return;
        }
        const ack = Buffer.from(output.subarray(0, 25));
        ack[0] = 5;
        socket.send(ack);
        frames.push(JSON.parse(output.subarray(25).toString()));
      });
      return waitFor(() => socketReady, "Runtime did not attach the stopped conversation");
    }
    function send(id, method, params) {
      socket.send(Buffer.concat([Buffer.of(2), Buffer.from(JSON.stringify({ jsonrpc: "2.0", id, method, params }))]));
    }
    const answer = id => waitFor(() => frames.find(frame => frame.id === id), "Missing answer for " + id);
    try {
      runtime = spawn(process.env.CMA_RUNTIME_TEST_BINARY ?? "/usr/local/bin/layer4-runtime", [], {
        detached: true, cwd: directory, stdio: ["ignore", "ignore", "pipe"],
        env: { PATH: process.env.PATH, TMPDIR: directory, CHRONO_RUNTIME_HOME: home,
          CHRONO_RUNTIME_STATE_ROOT: join(directory, "state"), CHRONO_SANDBOX_ID: sandbox,
          CHRONO_RUNTIME_HOME_IDENTITY: supervisor.homeIdentity, CHRONO_RUNTIME_GENERATION: "1",
          CHRONO_RUNTIME_BIND: "127.0.0.1:19412", CHRONO_RUNTIME_CONTROL_TOKEN: control["x-cma-runtime-token"] },
      });
      runtime.stderr.setEncoding("utf8");
      runtime.stderr.on("data", chunk => { runtimeLog = (runtimeLog + chunk).slice(-12000); });
      const boot = await supervisor.ready();
      await supervisor.bootstrap(randomBytes(32).toString("hex"));
      const config = [
        'model="gpt-5.6-sol"', 'model_provider="fixture"', 'web_search="disabled"',
        'approval_policy="never"', '[model_providers.fixture]', 'name="Exact HTTP Stop fixture"',
        'base_url="' + model.origin + '/v1"', 'wire_api="responses"', 'requires_openai_auth=false',
      ].join("\n");
      const agentHome = join(home, ".cma/agents", slot, "home");
      const open = { rt_op_id: operationId("open-exact-stop"), resources: { agent_id: slot,
        worktree: { workspace: "default-project", name: "wt-1" }, base: "HEAD",
        files: [{ path: "config.toml", bytes: [...Buffer.from(config)] }] },
        launch: { program: bridge, env: { CODEX_HOME: agentHome, CODEX_PATH: binary } } };
      const { receipt } = await supervisor.post("/runtime/agents/open-complete",
        supervisor.envelope(open, { workspaceId: "default-workspace" }));
      const { conversation_id: sessionId, resources } = receipt;
      const challenge = await supervisor.post("/runtime/agents/" + slot + "/manager-ownership/challenge", owner);
      await supervisor.post("/runtime/agents/" + slot + "/manager-ownership/confirm", { owner, nonce: challenge.nonce });
      const query = new URLSearchParams({ outputAck: "1", bootId: boot, rtOpId: receipt.rt_op_id,
        conversationId: sessionId });
      const ready = await attach(query);
      const stream = ready.outputAcknowledgement.streamId;
      assert.deepEqual(ready.managerOwnership.owner, owner);
      send("mode", "session/set_mode", { sessionId, modeId: "agent-full-access" });
      assert.equal((await answer("mode")).error, undefined);

      const first = dispatchKey(sessionId, 8);
      const successor = dispatchKey(sessionId, 9);
      const prompt = (key, text) => send(key, "session/prompt", { sessionId, prompt: [{ type: "text", text }] });
      const work = join(resources.worktree_path, "stop-work.log");
      prompt(first, "Run the fixture's commands one at a time.");
      await waitFor(() => existsSync(work) && readFileSync(work, "utf8") === "first\nactive\n",
        "The two native commands did not start in order");
      assertInstalledProducer(runtime.pid);
      const toolPid = Number(readFileSync(join(resources.worktree_path, "stop-tool.pid"), "utf8"));
      assert(Number.isSafeInteger(toolPid) && toolPid > 1 && existsSync("/proc/" + toolPid),
        "The exact-stop fixture needs a live native shell");

      const disconnected = new Promise(resolve => socket.addEventListener("close", resolve, { once: true }));
      socket.close();
      await disconnected;
      const stopPath = origin + "/runtime/agents/" + slot + "/stale-turn/stop";
      const request = { rt_op_id: operationId("interrupt-exact-turn"), target: {
        sandbox_id: sandbox, slot, runtime: origin, runtime_boot: boot, runtime_generation: 1,
        conversation_id: sessionId, conversation_generation: 1, command_id: "exact-stop",
        operation_sequence: 1, turn_sequence: 8, writer_epoch: 1, stream_id: stream } };
      async function submitStop() {
        const reply = await fetch(stopPath, { method: "POST", headers: { ...ownership, "content-type": "application/json" },
          body: JSON.stringify(request), signal: AbortSignal.timeout(5000) });
        assert.equal(reply.status, 202, await reply.text());
      }
      await submitStop();
      await waitFor(() => !existsSync("/proc/" + toolPid),
        "The native shell was still running while the conversation connection was closed");
      assert.equal(readFileSync(work, "utf8"), "first\nactive\n");
      query.set("streamId", stream);
      await attach(query);
      assert.equal((await answer(first)).result?.stopReason, "cancelled");
      prompt(successor, "Successor prompt. Reply without running a tool.");
      await waitFor(() => model.state.successorStarted, "The next native prompt did not start");
      await submitStop();
      model.releaseSuccessor();
      assert.equal((await answer(successor)).result?.stopReason, "end_turn");
      assert.equal(frames.filter(frame => frame.id === first).length, 1);
      assert.equal(frames.filter(frame => frame.id === successor).length, 1);
      assert.equal(frames.filter(frame => frame.method === "cma/codex/turn-stop-fence").length, 0);
      assert.equal(model.state.commands.length, 2);
      assert.equal(readFileSync(work, "utf8"), "first\nactive\n");
    } finally {
      socket?.close();
      try { await stop(runtime); }
      finally {
        try { await model.close(); }
        finally { rmSync(directory, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 }); }
      }
    }
  });
