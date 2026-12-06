const assert = require("node:assert/strict");
const { execFileSync } = require("node:child_process");
const { mkdtempSync, mkdirSync, writeFileSync, rmSync } = require("node:fs");
const { createServer } = require("node:http");
const { tmpdir } = require("node:os");
const { join } = require("node:path");
const { test } = require("node:test");
const { bridgePath, processRpc } = require("./native_tools_fixture.cjs");

function toolNames(request) {
  // Newer CLI requests carry native declarations in additional_tools items.
  const tools = request.tools ?? request.input.filter((item) => item.type === "additional_tools").flatMap((item) => item.tools);
  assert(tools.length > 0, "native tool inventory must not disappear");
  return tools.map((tool) => tool.name ?? tool.type);
}

async function modelFixture() {
  const calls = [];
  const catalogue = { status: 200, calls: 0 };
  let error;
  const server = createServer(async (request, response) => {
    try {
      if (request.method === "GET" && request.url === "/v1/models") {
        catalogue.calls += 1;
        assert.equal(request.headers["user-agent"], "chrono-bot/1.0");
        assert.equal(request.headers.accept, "application/json");
        assert.equal(request.headers.authorization, undefined);
        response.writeHead(catalogue.status, { "content-type": "application/json" });
        response.end(JSON.stringify({ data: ["gpt-6.2-sol", "gpt-6.2-astra", "gpt-image-2"].map((id) => ({ id })) }));
        return;
      }
      assert.equal(request.method, "POST");
      assert.equal(request.url, "/v1/responses");
      let body = "";
      for await (const chunk of request) {
        body += chunk;
        assert(body.length < 2 * 1024 * 1024);
      }
      calls.push(JSON.parse(body));
      response.writeHead(200, { "content-type": "text/event-stream", "cache-control": "no-store" });
      const id = "resp_settings_" + calls.length;
      const item = { id: "msg_settings_" + calls.length, type: "message", role: "assistant",
        status: "completed", content: [{ type: "output_text", text: "Settings fixture.", annotations: [] }] };
      const send = (event) => response.write("data: " + JSON.stringify(event) + "\n\n");
      send({ type: "response.created", response: { id, status: "in_progress", output: [] } });
      send({ type: "response.output_item.added", output_index: 0, item: { ...item, status: "in_progress" } });
      send({ type: "response.output_item.done", output_index: 0, item });
      send({ type: "response.completed", response: { id, status: "completed", output: [item],
        usage: { input_tokens: 1, output_tokens: 1, total_tokens: 2 } } });
      response.end();
    } catch (failure) {
      error = failure;
      if (!response.headersSent) response.writeHead(500);
      response.end();
    }
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return { calls, catalogue, origin: "http://127.0.0.1:" + server.address().port,
    check() { if (error) throw error; },
    async close() { server.closeAllConnections(); await new Promise((resolve) => server.close(resolve)); } };
}

function config(directory, provider, origin) {
  mkdirSync(directory);
  writeFileSync(join(directory, "config.toml"), [
    'model = "gpt-6"', 'model_reasoning_effort = "high"',
    'model_provider = "' + provider + '"', 'web_search = "disabled"',
    'approval_policy = "never"', 'sandbox_mode = "danger-full-access"',
    '[model_providers.' + provider + ']', 'name = "Offline settings fixture"',
    'base_url = "' + origin + '/v1"', 'wire_api = "responses"', 'requires_openai_auth = false',
  ].join("\n"));
}

function choice(response, id) {
  return response.configOptions.find((option) => option.id === id);
}

test("pinned ACP preserves native fallback and supports managed settings across model changes and reload", { timeout: 120000 }, async () => {
  const binary = process.env.CMA_CODEX_TEST_BINARY ?? "/usr/local/bin/codex";
  assert.match(execFileSync(binary, ["--version"], { encoding: "utf8" }).trim(), /^codex-cli 0\.(147|165)\.0$/);
  const directory = mkdtempSync(join(tmpdir(), "cma-managed-model-test-"));
  const program = process.env.CMA_ACP_TEST_BRIDGE ?? bridgePath;
  const fixture = await modelFixture();
  const homes = Object.fromEntries(["patched", "other"].map((name) => [name, join(directory, name)]));
  for (const [name, path] of Object.entries(homes)) config(path, name === "other" ? "cma_test" : "cma", fixture.origin);
  let bridge;
  const connect = async (name) => {
    bridge = processRpc(process.execPath, [program], { cwd: directory,
      env: { PATH: process.env.PATH, CODEX_HOME: homes[name], CODEX_PATH: binary } });
    await bridge.call("initialize", { protocolVersion: 1, clientCapabilities: {} });
  };
  const prompt = async (sessionId) => {
    await bridge.call("session/prompt", { sessionId,
      prompt: [{ type: "text", text: "Reply briefly without using tools." }] });
    fixture.check();
    return fixture.calls.at(-1);
  };
  const apply = async (sessionId, model, effort, mode) => {
    await bridge.call("session/set_model", { sessionId, modelId: model + "[" + effort + "]" });
    const configured = await bridge.call("session/set_config_option", {
      sessionId, configId: "reasoning_effort", value: effort,
    });
    assert.equal(choice(configured, "model").currentValue, model);
    assert.equal(choice(configured, "reasoning_effort").currentValue, effort);
    await bridge.call("session/set_mode", { sessionId, modeId: mode });
  };
  try {
    await connect("patched");
    const session = await bridge.call("session/new", { cwd: directory, mcpServers: [] });
    assert.deepEqual(session.models.availableModels.filter((model) => model.modelId.startsWith("gpt-6[")).map((model) => model.modelId),
      ["gpt-6[low]", "gpt-6[medium]", "gpt-6[high]", "gpt-6[xhigh]"]);
    assert.equal(fixture.catalogue.calls, 0, "default startup must not wait on catalogue HTTP");
    const native = await prompt(session.sessionId);
    assert.equal(native.model, "gpt-6");
    assert.equal(native.reasoning.effort, "high");
    await apply(session.sessionId, "gpt-6", "medium", "read-only");
    await assert.rejects(bridge.call("session/set_model", { sessionId: session.sessionId, modelId: "unconfigured-model[medium]" }));
    await assert.rejects(bridge.call("session/set_model", { sessionId: session.sessionId, modelId: "gpt-6[minimal]" }));
    const managed = await prompt(session.sessionId);
    assert.equal(managed.model, "gpt-6");
    assert.equal(managed.reasoning.effort, "medium");
    assert(managed.instructions === native.instructions, "native fallback instructions must stay unchanged");
    assert.deepEqual(toolNames(managed), toolNames(native), "native fallback tools must stay unchanged");

    for (const model of ["gpt-6.2-sol", "gpt-6.2-astra"]) {
      await apply(session.sessionId, model, "high", "agent-full-access");
      const selected = await prompt(session.sessionId);
      assert.equal(selected.model, model);
      assert.equal(selected.reasoning.effort, "high");
      assert.equal(selected.instructions, native.instructions);
      assert(toolNames(selected).some(name => name === "functions" || name === "exec_command"));
    }
    assert.equal(fixture.catalogue.calls, 2);
    await assert.rejects(bridge.call("session/set_model", { sessionId: session.sessionId, modelId: "gpt-image-2[high]" }));
    assert.equal(fixture.catalogue.calls, 2, "image models are not Agent text models");
    await assert.rejects(bridge.call("session/set_model", { sessionId: session.sessionId, modelId: "gpt-9-absent[high]" }));
    fixture.catalogue.status = 403;
    await assert.rejects(bridge.call("session/set_model", { sessionId: session.sessionId, modelId: "gpt-6.2-sol[high]" }));
    fixture.catalogue.status = 200;
    assert.equal((await prompt(session.sessionId)).model, "gpt-6.2-astra", "refused settings keep the previous model");

    const alternate = session.models.availableModels.find((model) => model.modelId === "gpt-5.6-sol[high]");
    assert(alternate, "test alternative must be advertised by the actual pinned runtime");
    await apply(session.sessionId, "gpt-5.6-sol", "high", "agent-full-access");
    assert.equal((await prompt(session.sessionId)).model, "gpt-5.6-sol");
    await bridge.close();
    await connect("patched");
    await bridge.call("session/load", { sessionId: session.sessionId, cwd: directory, mcpServers: [] });
    await apply(session.sessionId, "gpt-6.2-sol", "high", "agent-full-access");
    assert.equal((await prompt(session.sessionId)).model, "gpt-6.2-sol");
    await apply(session.sessionId, "gpt-6", "high", "agent-full-access");
    const restored = await prompt(session.sessionId);
    assert.equal(restored.model, "gpt-6");
    assert.equal(restored.reasoning.effort, "high");
    assert(restored.instructions === native.instructions, "restored native fallback instructions must stay unchanged");
    await bridge.close();

    await connect("other");
    const other = await bridge.call("session/new", { cwd: directory, mcpServers: [] });
    assert(!other.models.availableModels.some((model) => model.modelId.startsWith("gpt-6[")));
    await assert.rejects(bridge.call("session/set_model", { sessionId: other.sessionId, modelId: "gpt-6[medium]" }));
  } finally {
    await bridge?.close();
    await fixture.close();
    rmSync(directory, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
  }
});
