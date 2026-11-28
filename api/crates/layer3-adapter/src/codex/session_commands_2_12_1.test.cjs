const assert = require("node:assert/strict");
const { mkdtempSync, readFileSync, rmSync, writeFileSync } = require("node:fs");
const { tmpdir } = require("node:os");
const { join } = require("node:path");
const { pathToFileURL } = require("node:url");
const { before, after, test } = require("node:test");
const { sessionCommands } = require("./session_commands_2_12_1.cjs");

let directory, CodexAcpServer;
before(async () => {
  const source = process.env.CMA_ACP_2_12_1_SOURCE;
  assert(source, "Set CMA_ACP_2_12_1_SOURCE to the pinned ACP bundle");
  const patched = sessionCommands(readFileSync(source, "utf8"));
  // Import the real patched server without running its CLI entry point.
  const parts = patched.split("// src/index.ts\n");
  assert.equal(parts.length, 2, "Expected a single ACP CLI entry point");
  directory = mkdtempSync(join(tmpdir(), "cma-command-lifecycle-"));
  const modulePath = join(directory, "bridge.mjs");
  writeFileSync(modulePath, parts[0] + "\nexport { CodexAcpServer };\n");
  ({ CodexAcpServer } = await import(pathToFileURL(modulePath).href));
});
after(() => {
  if (directory) rmSync(directory, { recursive: true, force: true });
});

function fixture(account, listSkills) {
  const updates = [];
  const server = new CodexAcpServer(
    { notify: async (_method, params) => updates.push(params.update) },
    { listSkills, subscribeToSessionEvents: async () => {}, waitForSessionNotifications: async () => {} },
  );
  const state = {
    sessionId: "fixture-session", cwd: directory, additionalDirectories: [],
    account, clientCapabilities: { airClient: false }, currentModelId: "fixture-model",
    subagents: server.createSubagentRouter("fixture-session"),
  };
  server.sessions.set(state.sessionId, state);
  return {
    server, state,
    catalogues: () => updates.filter(update => update.sessionUpdate === "available_commands_update"),
    refresh: () => server.prompt({
      sessionId: state.sessionId, prompt: [{ type: "text", text: "/skills" }],
    }),
  };
}

function skills(name) {
  return { data: [{ skills: [
    { name, enabled: true },
    { name: "disabled-fixture", enabled: false },
  ] }] };
}

test("only a ChatGPT account advertises logout", async () => {
  for (const account of [{ type: "chatgpt" }, { type: "apiKey" }, null]) {
    const { server, state, catalogues } = fixture(account, async () => skills("current"));
    await server.availableCommands.publish(state);
    assert.equal(catalogues().length, 1);
    const names = catalogues()[0].availableCommands.map(command => command.name);
    assert(names.includes("$current"));
    assert(!names.includes("$disabled-fixture"));
    assert.equal(names.includes("logout"), account?.type === "chatgpt");
  }
});

for (const interruption of ["none", "session-generation", "session-replaced", "app-server-loss"]) {
  test(`/skills refresh respects ${interruption} and deduplicates unchanged commands`, { timeout: 10000 }, async () => {
    const reached = Promise.withResolvers();
    const pending = Promise.withResolvers();
    let reads = 0;
    let lossListener;
    const { server, state, catalogues, refresh } = fixture(null, async () => {
      reads += 1;
      // The first read supplies /skills text. Stall the publication's own read.
      if (reads === 2) {
        reached.resolve();
        return pending.promise;
      }
      return skills("refreshed");
    });
    if (interruption === "app-server-loss") {
      server.recovery = {
        generation: 1, ensureSessionReady: async () => {},
        onGenerationLost(generation, listener) {
          assert.equal(generation, 1);
          lossListener = listener;
          return () => { lossListener = undefined; };
        },
      };
    }
    const first = refresh();
    try {
      await Promise.race([reached.promise, first.then(() => assert.fail("Refresh completed before the held read"))]);
      if (interruption === "session-generation") server.bumpSessionGeneration(state.sessionId);
      if (interruption === "session-replaced") server.sessions.set(state.sessionId, { ...state });
      if (interruption === "app-server-loss") {
        assert.equal(typeof lossListener, "function");
        lossListener();
      }
    } finally {
      pending.resolve(skills("refreshed"));
    }
    assert.equal((await first).stopReason, "end_turn");
    assert.equal(catalogues().length, interruption === "none" ? 1 : 0);
    assert.equal((await refresh()).stopReason, "end_turn");
    assert.equal(catalogues().length, 1);
    assert(catalogues()[0].availableCommands.some(command => command.name === "$refreshed"));
    assert.equal((await refresh()).stopReason, "end_turn");
    assert.equal(catalogues().length, 1);
  });
}
