const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
const { randomBytes } = require("node:crypto");
const { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } = require("node:fs");
const { tmpdir } = require("node:os");
const { join } = require("node:path");
const { test } = require("node:test");
const { operationId, supervisorFixture } = require("./supervisor_fixture.cjs");
const { bridgePath, names, processRpc, stop, fixture } = require("./native_tools_fixture.cjs");

test("pinned Codex keeps exact native tool names through live key rotation and conversation reload", { timeout: 120000 }, async () => {
  const directory = mkdtempSync(join(tmpdir(), "cma-native-tools-"));
  const agentHome = join(directory, "agent");
  const runtimeHome = join(directory, "runtime");
  mkdirSync(agentHome, { mode: 0o700 });
  mkdirSync(runtimeHome, { mode: 0o700 });
  const server = await fixture();
  let runtime;
  let bridge;
  const supervisor = supervisorFixture("http://127.0.0.1:19090", "native-tools-fixture");
  const credential = () => randomBytes(32).toString("hex");
  const program = process.env.CMA_ACP_TEST_BRIDGE ?? bridgePath;
  const connect = async () => {
    bridge = processRpc(process.execPath, [program], {
      cwd: directory, env: { PATH: process.env.PATH, CODEX_HOME: agentHome,
        CODEX_PATH: process.env.CMA_CODEX_TEST_BINARY ?? "/usr/local/bin/codex" },
    });
    const hello = await bridge.call("initialize", { protocolVersion: 1, clientCapabilities: {} });
    assert.equal(hello.agentCapabilities.mcpCapabilities.http, true);
  };
  const tools = [{ type: "http", name: "cmaeg", url: "http://127.0.0.1:9093/", headers: [] }];
  try {
    writeFileSync(join(agentHome, "config.toml"), [
      'model = "gpt-5.6-sol"', 'model_provider = "cma_test"', 'web_search = "disabled"',
      '[model_providers.cma_test]', 'name = "Offline native tools fixture"',
      'base_url = "' + server.origin + '/v1"', 'wire_api = "responses"', 'requires_openai_auth = false',
    ].join("\n"));
    runtime = spawn(process.env.CMA_RUNTIME_TEST_BINARY ?? "/usr/local/bin/layer4-runtime", [], {
      cwd: directory, detached: true, stdio: ["ignore", "ignore", "ignore"],
      env: { PATH: process.env.PATH, TMPDIR: directory, CHRONO_RUNTIME_HOME: runtimeHome,
        CHRONO_RUNTIME_STATE_ROOT: join(directory, "state"), CHRONO_SANDBOX_ID: "native-tools-fixture",
        CHRONO_RUNTIME_HOME_IDENTITY: supervisor.homeIdentity, CHRONO_RUNTIME_GENERATION: "1", CHRONO_RUNTIME_BIND: "127.0.0.1:19090",
        CHRONO_TOOL_PROXY_URL: server.origin + "/mcp" },
    });
    await supervisor.ready();
    server.state.expectedCredential = credential();
    await supervisor.bootstrap(server.state.expectedCredential);
    const installed = JSON.parse(readFileSync(join(directory, "cma-checkpoints/runtime-state/install-v2.json"), "utf8"));
    assert.equal(installed.sandbox_id, "native-tools-fixture");
    assert.equal(installed.state, "completed");
    const checkProxy = async (generation) => {
      const status = await supervisor.post("/runtime/control", { t: "tool_proxy_status",
        sandbox_id: "native-tools-fixture", generation: 1, endpoint: server.origin + "/mcp",
        credential_generation: generation });
      assert.equal(status.t, "tool_proxy_status");
    };
    await checkProxy(1);
    await connect();
    const created = await bridge.call("session/new", { cwd: directory, mcpServers: tools });
    assert.equal(typeof created.sessionId, "string");
    for (let phase = 0; phase < 3; phase++) {
      if (phase === 1) {
        server.state.expectedCredential = credential();
        const request = { rt_op_id: operationId("rotate-key-2"),
          credential: { value: server.state.expectedCredential, custody_generation: 2 } };
        const rotated = await supervisor.post("/runtime/control", { t: "rotate_credential",
          d: supervisor.envelope(request, { fence: 2 }) });
        assert.equal(rotated.t, "rotate_credential");
        assert.equal(rotated.d.receipt.installed, true);
        await checkProxy(2);
      }
      if (phase === 2) {
        await bridge.close(); await connect();
        await bridge.call("session/load", { sessionId: created.sessionId, cwd: directory, mcpServers: tools });
      }
      server.state.round = 0;
      const before = server.state.calls.length;
      await bridge.call("session/prompt", { sessionId: created.sessionId,
        prompt: [{ type: "text", text: "Execute the offline native tool fixture." }] });
      if (server.state.error) throw server.state.error;
      const calls = server.state.calls.slice(before);
      assert.deepEqual(calls.map((call) => call.name).sort(), names);
      assert(calls.every((call) => call.credential === server.state.expectedCredential));
    }
  } finally {
    await bridge?.close(); await stop(runtime); await server.close();
    rmSync(directory, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
  }
});
