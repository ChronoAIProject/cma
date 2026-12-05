const assert = require("node:assert/strict");
const { mkdtempSync, readFileSync, rmSync, writeFileSync } = require("node:fs");
const { createServer } = require("node:http");
const { tmpdir } = require("node:os");
const { join } = require("node:path");
const { performance } = require("node:perf_hooks");
const { test } = require("node:test");
const { setTimeout: delay } = require("node:timers/promises");
const { processRpc } = require("./native_tools_fixture.cjs");
const { bridgePath } = require("./persist_conversations.cjs");

const tool = `
import os
from pathlib import Path
import signal
import sys
import time

signal.signal(signal.SIGTERM, signal.SIG_IGN)
reader, writer = os.pipe()
child = os.fork()
if child == 0:
    os.close(reader)
    os.setpgid(0, 0)
    os.write(writer, b"1")
    os.close(writer)
    time.sleep(25)
    os._exit(0)
os.close(writer)
assert os.read(reader, 1) == b"1"
os.close(reader)
path = Path(sys.argv[1])
pending = path.with_suffix(".pending")
pending.write_text(f"{os.getpid()} {child}")
pending.replace(path)
os.waitpid(child, 0)
`;

function readIfPresent(path) {
  try {
    return readFileSync(path, "utf8");
  } catch (error) {
    if (error.code === "ENOENT" || error.code === "ESRCH") return null;
    throw error;
  }
}

function processStart(pid) {
  const stat = readIfPresent("/proc/" + pid + "/stat");
  if (stat === null) return null;
  const fields = stat.slice(stat.lastIndexOf(")") + 2).split(" ");
  assert.match(fields[19], /^[0-9]+$/, "process observation must contain a start time");
  return fields[19];
}

function toolItem(request, marker, directory, round) {
  const command = { cmd: "/usr/bin/python3 tool.py " + marker, workdir: directory,
    yield_time_ms: 1000, max_output_tokens: 1000 };
  const tools = request.tools ?? request.input.filter(item => item.type === "additional_tools").flatMap(item => item.tools);
  const codeMode = tools.find(item => item.name === "functions")?.tools?.some(item => item.name === "exec");
  const id = { id: "fc_reap_" + round, call_id: "call_reap_" + round, status: "completed" };
  if (codeMode) {
    return { ...id, type: "custom_tool_call", namespace: "functions", name: "exec",
      input: "text(await tools.exec_command(" + JSON.stringify(command) + "));" };
  }
  assert(tools.some(item => item.name === "exec_command"), "the native shell tool must be offered");
  return { ...id, type: "function_call", name: "exec_command", arguments: JSON.stringify(command) };
}

function finishModelResponse(send, response, id, item) {
  send({ type: "response.output_item.added", output_index: 0, item: { ...item, status: "in_progress" } });
  if (item.type === "message") {
    const part = item.content[0];
    const identity = { item_id: item.id, output_index: 0, content_index: 0 };
    send({ type: "response.content_part.added", ...identity, part: { ...part, text: "" } });
    send({ type: "response.output_text.delta", ...identity, delta: part.text });
    send({ type: "response.output_text.done", ...identity, text: part.text });
    send({ type: "response.content_part.done", ...identity, part });
  }
  send({ type: "response.output_item.done", output_index: 0, item });
  send({ type: "response.completed", response: { id, status: "completed", output: [item],
    usage: { input_tokens: 1, output_tokens: 1, total_tokens: 2 } } });
  response.end();
}

test("Interrupt reaps the active Turn's tool group before its terminal response", { timeout: 60000 }, async () => {
  const directory = mkdtempSync(join(tmpdir(), "cma-interrupt-reap-"));
  let round = 0;
  let modelError;
  const model = createServer(async (request, response) => {
    try {
      assert.equal(request.url, "/v1/responses");
      let body = "";
      for await (const chunk of request) body += chunk;
      round += 1;
      const id = "resp_reap_" + round;
      response.writeHead(200, { "content-type": "text/event-stream" });
      const send = frame => response.write("data: " + JSON.stringify(frame) + "\n\n");
      send({ type: "response.created", response: { id, status: "in_progress", output: [] } });
      if (round === 4) return; // Keep the active Turn interruptible after the shell yields.
      const item = round === 1 || round === 3
        ? toolItem(JSON.parse(body), round === 1 ? "previous-pids" : "active-pids", directory, round)
        : { id: "message_" + round, type: "message", role: "assistant", status: "completed",
            content: [{ type: "output_text", text: "Interrupt fixture continuation.", annotations: [] }] };
      finishModelResponse(send, response, id, item);
    } catch (error) {
      modelError = error;
      response.destroy();
    }
  });
  await new Promise(resolve => model.listen(0, "127.0.0.1", resolve));
  let bridge;
  let active = [];
  let previous = [];
  let terminal;
  const observedOutput = [];

  function identities(marker) {
    const pids = readIfPresent(join(directory, marker))?.split(" ").map(Number);
    assert(pids?.length === 2 && pids.every(pid => Number.isSafeInteger(pid) && pid > 1), "fixture must start both processes");
    return pids.map(pid => {
      const started = processStart(pid);
      assert(started, "fixture process must exist before cancellation");
      return { pid, started };
    });
  }

  try {
    writeFileSync(join(directory, "tool.py"), tool);
    writeFileSync(join(directory, "config.toml"), [
      'model="gpt-6"', 'model_provider="fixture"', 'web_search="disabled"', 'approval_policy="never"',
      '[model_providers.fixture]', 'name="Local Interrupt fixture"',
      'base_url="http://127.0.0.1:' + model.address().port + '/v1"', 'wire_api="responses"',
      'requires_openai_auth=false',
    ].join("\n"));
    bridge = processRpc(process.execPath, [process.env.CMA_ACP_TEST_BRIDGE ?? bridgePath], {
      cwd: directory, env: { PATH: process.env.PATH, CODEX_HOME: directory,
        CODEX_PATH: process.env.CMA_CODEX_TEST_BINARY ?? "/usr/local/bin/codex" },
    }, frame => {
      if (frame.result?.stopReason === "cancelled") {
        terminal = {
          activeGone: active.map(({ pid, started }) => processStart(pid) !== started),
          previousAlive: previous.map(({ pid, started }) => processStart(pid) === started),
        };
      }
      if (frame.method === "session/update") observedOutput.push(frame.params);
    }, 15000);
    await bridge.call("initialize", { protocolVersion: 1, clientCapabilities: {} });
    const { sessionId } = await bridge.call("session/new", { cwd: directory, mcpServers: [] });
    await bridge.call("session/set_mode", { sessionId, modeId: "agent-full-access" });
    const prompt = text => bridge.call("session/prompt", { sessionId, prompt: [{ type: "text", text }] });
    assert.equal((await prompt("Start the first background tool and finish.")).stopReason, "end_turn");
    previous = identities("previous-pids");
    const pending = prompt("Keep the second Turn and its tool active.");
    void pending.catch(() => {});
    const deadline = performance.now() + 10000;
    while (round < 4 || !readIfPresent(join(directory, "active-pids"))) {
      if (modelError) throw modelError;
      assert(performance.now() < deadline, "the second Turn must reach its held model request");
      await delay(25);
    }
    active = identities("active-pids");
    bridge.notify("session/cancel", { sessionId });
    assert.equal((await pending).stopReason, "cancelled");
    assert.deepEqual(terminal, { activeGone: [true, true], previousAlive: [true, true] });
    const from = observedOutput.length;
    assert.equal((await prompt("Continue in this conversation.")).stopReason, "end_turn");
    const continuedText = observedOutput.slice(from)
      .filter(frame => frame.sessionId === sessionId && frame.update?.sessionUpdate === "agent_message_chunk")
      .map(frame => frame.update.content?.text ?? "")
      .join("");
    assert.match(continuedText, /Interrupt fixture continuation/);
    if (modelError) throw modelError;
  } finally {
    await bridge?.close();
    model.closeAllConnections();
    await new Promise(resolve => model.close(resolve));
    rmSync(directory, { recursive: true, force: true });
  }
});
