// Keep the bridge's process-local time distinct from the control plane's time.
function createCancelObservation(enabled, createHash, randomUUID, write) {
  const prompts = enabled ? new WeakMap() : null;
  const generation = enabled ? randomUUID() : null;
  const started = enabled ? process.hrtime.bigint() : null;
  let remaining = 8192;

  function fingerprint(domain, identity) {
    const length = Buffer.alloc(8);
    length.writeBigUInt64BE(BigInt(Buffer.byteLength(identity)));
    return createHash("sha256").update(domain)
      .update(length).update(identity).update(Buffer.alloc(8)).digest("hex");
  }

  function record(observation, stage, result) {
    if (observation === undefined || remaining === 0) return;
    const elapsedUs = (process.hrtime.bigint() - started) / 1000n;
    remaining -= 1;
    const fields = remaining === 0
      ? [generation, elapsedUs, "-", "-", "truncated", "ok"]
      : [generation, elapsedUs, observation.correlation, observation.session, stage, result];
    try {
      write("cma-cancel-observation-v1 " + fields.join(" ") + "\n");
    } catch {
      // Diagnostics use a best-effort sink. Cancelling an Agent must still work.
      remaining = 0;
    }
  }

  return {
    track(prompt, id, sessionId) {
      if (!prompts || typeof id !== "string" || !/^cma-prompt-v1-[a-f0-9]{64}$/.test(id)) return;
      prompts.set(prompt, {
        correlation: fingerprint("cma-terminal-prompt-v1", id),
        session: fingerprint("cma-terminal-cancel-session-v1", sessionId),
      });
    },
    receive(prompt, sessionId) {
      if (!prompts) return;
      const bound = prompts.get(prompt);
      const session = bound?.session ?? fingerprint("cma-terminal-cancel-session-v1", sessionId);
      const observation = { session, correlation: bound?.correlation ?? session, prompt };
      record(observation, "acp_cancel_received", bound ? "ok" : "target_unverified");
      return observation;
    },
    interruptSent(observation, turnId) {
      if (!observation) return;
      const exact = observation.prompt?.currentTurn?.turnId === turnId &&
        observation.correlation !== observation.session;
      if (!exact) observation.correlation = observation.session;
      record(observation, "native_interrupt_sent", exact ? "ok" : "target_unverified");
    },
    interrupt(observation, result) {
      record(observation, "native_interrupt_result", result);
    },
    terminal(prompt, status) {
      record(prompts?.get(prompt), "native_terminal_observed",
        ["completed", "interrupted", "failed"].includes(status) ? status : "other");
    },
    drained(prompt) {
      record(prompts?.get(prompt), "acp_notifications_drained", "ok");
    },
  };
}

function cancelObservationEdits() {
  const interruptFailed = '      logger.error(`${requestName} - turnInterrupt failed`, err);\n    } finally {';
  const beforeDrain = "      await this.codexAcpClient.waitForSessionNotifications(params.sessionId);\n" +
    "      if (turnCompleted[cmaAdministrativeStop]) {";
  return [
    ["  async cancel(params) {\n    const sessionState", "  async cancel(params) {\n" +
      "    const observation = cmaCancelObservation.receive(this.activePrompts.get(params.sessionId), params.sessionId);\n" +
      "    const sessionState"],
    ['await this.interruptSessionTurn(sessionState, "Cancel", false);',
      'await this.interruptSessionTurn(sessionState, "Cancel", false, observation);'],
    ["async interruptSessionTurn(sessionState, requestName, resolveInterruptedTurn) {",
      "async interruptSessionTurn(sessionState, requestName, resolveInterruptedTurn, observation) {"],
    ["const turnId = await this.getInterruptibleTurnId(sessionState, requestName);\n    if (!turnId) {",
      "const turnId = await this.getInterruptibleTurnId(sessionState, requestName);\n    if (!turnId) {\n" +
      '      cmaCancelObservation.interrupt(observation, "target_missing");'],
    ["        threadId: sessionState.sessionId,\n        turnId\n      }));\n      logger.log(",
      "        threadId: sessionState.sessionId,\n        turnId\n      }));\n" +
      '      cmaCancelObservation.interrupt(observation, "ok");\n      logger.log('],
    ['    try {\n      await this.runWithProcessCheck(() => this.codexAcpClient.turnInterrupt({\n        threadId: sessionState.sessionId,',
      '    try {\n      cmaCancelObservation.interruptSent(observation, turnId);\n' +
      '      await this.runWithProcessCheck(() => this.codexAcpClient.turnInterrupt({\n        threadId: sessionState.sessionId,'],
    [interruptFailed, '      cmaCancelObservation.interrupt(observation, "error");\n' + interruptFailed],
    ["    const activePrompt = this.trackActivePrompt(params.sessionId);",
      "    const activePrompt = this.trackActivePrompt(params.sessionId);\n" +
      "    cmaCancelObservation.track(activePrompt, dispatchKey, params.sessionId);"],
    [beforeDrain,
      "      const nativeTerminal = !turnCompleted[cmaAdministrativeStop];\n" +
      "      if (nativeTerminal) cmaCancelObservation.terminal(activePrompt, turnCompleted.turn?.status);\n" +
      "      await this.codexAcpClient.waitForSessionNotifications(params.sessionId);\n" +
      "      if (nativeTerminal) cmaCancelObservation.drained(activePrompt);\n" +
      "      if (turnCompleted[cmaAdministrativeStop]) {"],
  ];
}

module.exports = { createCancelObservation, cancelObservationEdits };
