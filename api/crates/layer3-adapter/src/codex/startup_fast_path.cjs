const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const { readFileSync, writeFileSync } = require("node:fs");
const { bridgePath } = require("./persist_conversations.cjs");

const sourceSha256 = "b2ea88eceac98988738f4fe53a8a7f602131c82bd27000609fdb6eaf26e68417";
const marker = "CMA_DEFER_EMPTY_PERSIST";

function startupFastPathEdits() {
  return [
    [
      `  async newSession(request) {
    const additionalDirectories = readAdditionalDirectories(request.cwd, request.additionalDirectories, request._meta);
    await this.refreshSkills(request.cwd, additionalDirectories);`,
      `  async newSession(request) {
    const additionalDirectories = readAdditionalDirectories(request.cwd, request.additionalDirectories, request._meta);
    if (this.cmaFreshSkillsReady || additionalDirectories.length > 0) {
      await this.refreshSkills(request.cwd, additionalDirectories);
    }
    this.cmaFreshSkillsReady = true;`,
    ],
    [
      `      await this.codexClient.sendRequest({
        method: "thread/name/set",
        params: { threadId: response.thread.id, name: "New Agent" }
      });`,
      `      const persistEmpty = () => this.codexClient.sendRequest({
        method: "thread/name/set",
        params: { threadId: response.thread.id, name: "New Agent" }
      });
      if (process.env.CMA_DEFER_EMPTY_PERSIST === "true") {
        this.cmaPendingPersist ??= new Map();
        this.cmaSuppressPlaceholderName ??= new Set();
        this.cmaSuppressPlaceholderName.add(response.thread.id);
        const pending = persistEmpty()
          .catch((error) => logger.error("Deferred empty conversation persist failed", error))
          .finally(() => {
            if (this.cmaPendingPersist.get(response.thread.id) === pending) {
              this.cmaPendingPersist.delete(response.thread.id);
            }
          });
        this.cmaPendingPersist.set(response.thread.id, pending);
      } else {
        await persistEmpty();
      }`,
    ],
    [
      `  async closeSession(sessionId) {
    try {
      await this.codexClient.threadUnsubscribe({ threadId: sessionId });`,
      `  async closeSession(sessionId) {
    try {
      await this.cmaPendingPersist?.get(sessionId);
      this.cmaSuppressPlaceholderName?.delete(sessionId);
      await this.codexClient.threadUnsubscribe({ threadId: sessionId });`,
    ],
    [
      `  subscribeToSessionMetadata(sessionId, eventHandler) {
    this.codexClient.onServerNotification(sessionId, (event) => {
      this.enqueueSessionNotification(sessionId, () => eventHandler(event));
    });
  }`,
      `  subscribeToSessionMetadata(sessionId, eventHandler) {
    this.codexClient.onServerNotification(sessionId, (event) => {
      if (event.method === "thread/name/updated" &&
          event.params?.threadName === "New Agent" &&
          this.cmaSuppressPlaceholderName?.delete(sessionId)) {
        return;
      }
      this.enqueueSessionNotification(sessionId, () => eventHandler(event));
    });
  }`,
    ],
    [
      `    return {
      sessionId,
      models: modelState,
      modes: modeState,
      ...this.createSessionConfigOptionsResponse(this.getSessionState(sessionId))
    };`,
      `    return {
      sessionId,
      models: modelState,
      modes: modeState,
      ...this.createSessionConfigOptionsResponse(this.getSessionState(sessionId)),
      ...(process.env.CMA_DEFER_EMPTY_PERSIST === "true" ? { _meta: { cma: { persistDeferred: true } } } : {})
    };`,
    ],
    [
      `    if (binding && !current.invalid && current.nativeCalls === 1 && !dead && alive()) {
      try {
        const requested = binding.value.mcpServers;
        const configured = await bounded(() => agent.codexAcpClient.getConfigMcpServerNames(binding.value.cwd));
        const exact = params.cwd === binding.value.cwd && requested.every(server =>
          !configured.has(server.name) &&
          canonical(params.config?.mcp_servers?.[server.name]) ===
            canonical(agent.codexAcpClient.createMcpSeverConfig(server)));
        if (exact && current.kind === "new") current.eligible = true;
        else if (exact && current.carried && live(current.carried)) current.eligible = true;
        else if (exact) {
          const inventory = await bounded(() => agent.codexAcpClient.codexClient.sendRequest({
            method: "thread/loaded/list", params: { limit: 128 }
          }));
          // This narrower absence rule also excludes an unobserved loaded
          // subagent racing our resume. A fresh native process has no threads.
          current.eligible = Array.isArray(inventory.data) && inventory.data.length === 0 &&
            inventory.nextCursor == null;
        }
      } catch { current.eligible = false; }
    }
    const result = await operation();`,
      `    let deferredConfigCheck = null;
    if (binding && !current.invalid && current.nativeCalls === 1 && !dead && alive()) {
      if (current.kind === "new") {
        const requested = binding.value.mcpServers;
        deferredConfigCheck = (async () => {
          try {
            const configured = await bounded(() => agent.codexAcpClient.getConfigMcpServerNames(binding.value.cwd));
            current.eligible = params.cwd === binding.value.cwd && requested.every(server =>
              !configured.has(server.name) &&
              canonical(params.config?.mcp_servers?.[server.name]) ===
                canonical(agent.codexAcpClient.createMcpSeverConfig(server)));
          } catch { current.eligible = false; }
        })();
      } else {
        try {
          const requested = binding.value.mcpServers;
          const configured = await bounded(() => agent.codexAcpClient.getConfigMcpServerNames(binding.value.cwd));
          const exact = params.cwd === binding.value.cwd && requested.every(server =>
            !configured.has(server.name) &&
            canonical(params.config?.mcp_servers?.[server.name]) ===
              canonical(agent.codexAcpClient.createMcpSeverConfig(server)));
          if (exact && current.carried && live(current.carried)) current.eligible = true;
          else if (exact) {
            const inventory = await bounded(() => agent.codexAcpClient.codexClient.sendRequest({
              method: "thread/loaded/list", params: { limit: 128 }
            }));
            // This narrower absence rule also excludes an unobserved loaded
            // subagent racing our resume. A fresh native process has no threads.
            current.eligible = Array.isArray(inventory.data) && inventory.data.length === 0 &&
              inventory.nextCursor == null;
          }
        } catch { current.eligible = false; }
      }
    }
    let result;
    try {
      result = await operation();
    } finally {
      if (deferredConfigCheck) await deferredConfigCheck;
    }`,
    ],
  ];
}

function replaceEdits(source, edits) {
  for (const [before, after] of edits) {
    assert.equal(source.split(before).length, 2, "Unexpected startup fast path insertion point");
    source = source.replace(before, after);
  }
  return source;
}

function applyStartupFastPath(source) {
  assert.equal(
    createHash("sha256").update(source).digest("hex"),
    sourceSha256,
    "Unexpected ACP composition for startup fast path",
  );
  return replaceEdits(source, startupFastPathEdits());
}

function withoutStartupFastPath(source) {
  if (!source.includes(marker)) return source;
  const original = replaceEdits(
    source,
    startupFastPathEdits().reverse().map(([before, after]) => [after, before]),
  );
  assert.equal(
    createHash("sha256").update(original).digest("hex"),
    sourceSha256,
    "Unexpected pre-startup-fast-path ACP composition",
  );
  return original;
}

module.exports = {
  sourceSha256,
  applyStartupFastPath,
  withoutStartupFastPath,
};
if (require.main === module) {
  assert.equal(process.argv.length, 2);
  writeFileSync(bridgePath, applyStartupFastPath(readFileSync(bridgePath, "utf8")));
}
