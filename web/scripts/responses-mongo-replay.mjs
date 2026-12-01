import assert from 'node:assert/strict';
import { existsSync, readFileSync, renameSync, writeFileSync } from 'node:fs';
import { registerHooks } from 'node:module';
import ts from 'typescript';

const sdkRoot = new URL('../src/api-client/', import.meta.url).href;
// The SDK uses emitted .js specifiers. Transpile the checkout's TS modules
// without bundling a browser app or replacing any SDK code.
registerHooks({
  resolve(specifier, context, next) {
    if (
      context.parentURL?.startsWith(sdkRoot) &&
      specifier.startsWith('.') &&
      specifier.endsWith('.js')
    ) {
      const source = new URL(specifier.slice(0, -3) + '.ts', context.parentURL);
      if (existsSync(source)) return next(source.href, context);
    }
    return next(specifier, context);
  },
  load(url, context, next) {
    if (!url.startsWith(sdkRoot) || !url.endsWith('.ts')) return next(url, context);
    const { outputText } = ts.transpileModule(readFileSync(new URL(url), 'utf8'), {
      compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
    });
    return { format: 'module', source: outputText, shortCircuit: true };
  },
});

const { ResponsesV2 } = await import('../src/api-client/responses-v2.ts');
const { resolveConfig, responseRequestId } = await import('../src/api-client/config.ts');
const [baseUrl, conversation, incrementalText, progressPath] = process.argv.slice(2);
assert.ok(['true', 'false'].includes(incrementalText));
const writerOn = incrementalText === 'true';
const calls = [];
const events = [];
const recoveries = [];
const receipts = [];
const replayRequests = [];
let lastAcknowledgedCursor = null;
let sawLiveDelta = false;

function replayProgress() {
  return JSON.stringify({
    incrementalText: writerOn,
    firstReplayGetRequestId: replayRequests[0]?.requestId ?? null,
    finalReplayGetRequestId: replayRequests.at(-1)?.requestId ?? null,
    lastAcknowledgedCursor,
  });
}

function saveReplayProgress() {
  if (!progressPath) return;
  const pendingPath = `${progressPath}.tmp`;
  // Leave the last complete snapshot readable even if the watchdog kills this process mid-write.
  writeFileSync(pendingPath, replayProgress());
  renameSync(pendingPath, progressPath);
}

const sdk = new ResponsesV2(
  resolveConfig({
    baseUrl,
    fetch: async (url, options) => {
      const { pathname, searchParams } = new URL(url);
      const replay =
        options.method === 'GET' && /^\/api\/v2\/responses\/[^/]+\/events$/.test(pathname)
          ? { requestId: new Headers(options.headers).get('x-request-id') }
          : undefined;
      if (replay) {
        replayRequests.push(replay);
        saveReplayProgress();
      }
      const response = await fetch(url, options);
      const returnedRequestId = responseRequestId(response);
      if (replay && returnedRequestId && returnedRequestId !== replay.requestId) {
        replay.requestId = returnedRequestId;
        saveReplayProgress();
      }
      calls.push({
        method: options.method,
        path: pathname,
        cursor: searchParams.get('starting_after'),
        status: response.status,
        responseId: response.headers.get('x-cma-response-id'),
        commandId: response.headers.get('x-cma-command-id'),
      });
      return response;
    },
  }),
);
try {
  saveReplayProgress();
  const result = await sdk.create(
    { conversation, input: 'question', stream: true },
    {
      idempotencyKey: 'capture-advance-fixture',
      onReceipt: (receipt) => receipts.push(receipt),
      onRecovery: (notice) =>
        recoveries.push({
          cursor: notice.startingAfter,
          acknowledged: lastAcknowledgedCursor,
          reason: notice.reason,
        }),
      onEvent: (event) => {
        events.push(event);
        if (event.type !== 'error') {
          lastAcknowledgedCursor = event.sequence_number;
          saveReplayProgress();
        }
        if (writerOn && event.type === 'response.output_text.delta' && !sawLiveDelta) {
          sawLiveDelta = true;
          console.log('first-live-delta');
        }
      },
    },
  );

  const expected = 'part A part B';
  assert.equal(result.status, 'completed');
  assert.equal(receipts.length, 1);
  const { responseId, commandId } = receipts[0];
  assert.equal(result.id, responseId);
  assert.ok(commandId);
  const identity = { status: 200, responseId, commandId };
  assert.deepEqual(calls, [
    { method: 'POST', path: '/api/v2/responses', cursor: null, ...identity },
    { method: 'GET', path: `/api/v2/responses/${responseId}/events`, cursor: '1', ...identity },
    { method: 'GET', path: `/api/v2/responses/${responseId}/events`, cursor: '4', ...identity },
  ]);
  assert.deepEqual(recoveries, [
    { cursor: 1, acknowledged: 1, reason: 'premature_eof' },
    { cursor: 4, acknowledged: 4, reason: 'premature_eof' },
  ]);
  assert.deepEqual(
    events.map((event) => event.sequence_number),
    events.map((_, index) => index),
  );
  const deltas = events.filter((event) => event.type === 'response.output_text.delta');
  assert.deepEqual(
    deltas.map((event) => event.delta),
    writerOn ? ['part A', ' part B'] : [expected],
  );
  assert.equal(events.filter((event) => event.type === 'response.output_text.done').length, 1);
  assert.equal(events.filter((event) => event.type === 'response.completed').length, 1);
  assert.equal(events.at(-1).type, 'response.completed');
  assert.equal(result.output[0].content[0].text, expected);
  console.log(commandId);
} catch (error) {
  // The Rust fixture reads stdout as a protocol. Keep failure diagnostics on stderr.
  console.error('Web SDK replay failed', replayProgress());
  throw error;
}
