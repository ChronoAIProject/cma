// @vitest-environment node
import { describe, expect, it } from 'vitest';
import { creditStopRecoveryPage, ProtocolError } from '@cma/client';
import { createRestWebClient } from './rest';
import { transport } from '../api-client/tests/resource-fixtures.js';
import { restTransport } from '../test/rest';

const original = {
  status: 'ready',
  agent_id: 'retained-agent',
  original_request: {
    text: '  比较三个方案\nKeep [literal] bytes.\r\n🦊  ',
    source: 'admitted_first_task',
    turn_sequence: null,
  },
};

it('reads original admitted text unchanged even before dispatch, without history scans or writes', async () => {
  const test = transport();
  test.answer(original);
  const result = await createRestWebClient(test.client).readAgentOriginalRequest!(
    original.agent_id,
  );
  expect(result).toEqual({
    kind: 'ready',
    agentId: original.agent_id,
    source: 'admitted-first-task',
    text: original.original_request.text,
    turnSequence: null,
  });
  expect(test.calls).toHaveLength(1);
  expect(test.calls[0]!.url).toBe(
    'https://cma.example.test/api/v1/agents/retained-agent/original-request',
  );
  expect(test.calls[0]!.init).toMatchObject({ method: 'GET', cache: 'no-store' });
  expect(test.calls[0]!.init.body).toBeUndefined();
});

it('preserves explicit unavailability instead of substituting a title, reply or first history page', async () => {
  const test = transport();
  test.answer({ status: 'unavailable', agent_id: original.agent_id, original_request: null });
  expect(
    await createRestWebClient(test.client).readAgentOriginalRequest!(original.agent_id),
  ).toEqual({ kind: 'unavailable', agentId: original.agent_id });
  expect(test.calls).toHaveLength(1);
});

it.each([
  { agent_id: 'other-agent' },
  { status: 'ready', original_request: null },
  { status: 'unavailable' },
  { original_request: { ...original.original_request, source: 'setup' } },
  { original_request: { ...original.original_request, turn_sequence: -1 } },
  { original_request: { ...original.original_request, turn_sequence: 0 } },
  { original_request: { ...original.original_request, text: null } },
])('rejects inconsistent original-request evidence %j', async (change) => {
  const test = transport();
  test.answer({ ...original, ...change });
  await expect(test.client.agents.originalRequest(original.agent_id)).rejects.toBeInstanceOf(
    ProtocolError,
  );
});

it('enforces the 256 KiB UTF-8 boundary without truncating the admitted request', async () => {
  const test = transport();
  const text = '🦊'.repeat(64 * 1024);
  test.answer({ ...original, original_request: { ...original.original_request, text } });
  const result = await test.client.agents.originalRequest(original.agent_id);
  expect(result.original_request?.text).toBe(text);
  test.answer({
    ...original,
    original_request: { ...original.original_request, text: text + 'a' },
  });
  await expect(test.client.agents.originalRequest(original.agent_id)).rejects.toBeInstanceOf(
    ProtocolError,
  );
});

it.each([401, 403, 404, 503])('retains HTTP %i as a read failure', async (status) => {
  const test = transport();
  test.answer({ detail: 'Synthetic refusal' }, status);
  await expect(test.client.agents.originalRequest(original.agent_id)).rejects.toMatchObject({
    status,
  });
  expect(test.calls).toHaveLength(1);
});

describe('Agent admission transport', () => {
  const options = { idempotencyKey: 'command-819' };

  it.each([
    [202, { id: 'operation-1', status: 'running' }],
    [202, { id: 'operation-1', status: 'waiting_for_connection' }],
    [200, { id: 'operation-1', status: 'ready', agent_id: 'agent-1' }],
  ] as const)('accepts an admission replay with HTTP %i and receipt %j', async (http, receipt) => {
    const test = restTransport();
    const client = createRestWebClient(test.sdk);
    const body = { name: 'New task', initial_message: 'Compare tools' };
    test.reply({ id: receipt.id, status: 'queued' }, 202);
    test.reply(receipt, http);
    await client.createAgentLifecycle!(body, options);
    await expect(client.createAgentLifecycle!(body, options)).resolves.toEqual(receipt);
    for (const [, init] of test.fetch.mock.calls) {
      expect(init?.body).toBe(JSON.stringify(body));
      expect(new Headers(init?.headers).get('Idempotency-Key')).toBe(options.idempotencyKey);
    }
  });

  it.each([
    [202, { id: 'operation-1', status: 'ready', agent_id: 'agent-1' }],
    [200, { id: 'operation-1', status: 'ready' }],
    [200, { id: 'operation-1', status: 'queued' }],
  ] as const)('rejects an invalid combination of HTTP %i and receipt %j', async (http, receipt) => {
    const test = restTransport();
    const client = createRestWebClient(test.sdk);
    test.reply(receipt, http);
    await expect(
      client.createAgentLifecycle!({ name: 'New task' }, options),
    ).rejects.toBeInstanceOf(ProtocolError);
  });

  it.each(['provisioning', 'queued'])(
    'preserves the %s receipt and observation clock',
    async (status) => {
      const test = restTransport();
      const client = createRestWebClient(test.sdk);
      const body = { name: 'Research', title_mode: 'named' as const };
      test.reply({ id: 'operation-1', status }, 202);
      await expect(client.createAgentLifecycle!(body, options)).resolves.toEqual({
        id: 'operation-1',
        status,
      });
      const [createPath, create] = test.fetch.mock.calls[0]!;
      expect(createPath).toBe('/api/agent-manager/v1/agents');
      expect(create).toMatchObject({
        method: 'POST',
        cache: 'no-store',
        body: JSON.stringify(body),
      });
      expect(new Headers(create?.headers).get('Idempotency-Key')).toBe(options.idempotencyKey);

      const operation = { id: 'operation-1', status: 'running', phase: 'preparing', events: [] };
      const date = 'Fri, 11 Dec 2026 07:00:00 GMT';
      test.fetch.mockResolvedValueOnce(Response.json(operation, { headers: { Date: date } }));
      await expect(client.readAgentLifecycle!('operation-1')).resolves.toEqual({
        ...operation,
        responseTime: Date.parse(date),
      });
      expect(test.fetch.mock.calls[1]?.[0]).toBe(
        '/api/agent-manager/v1/agent-lifecycle/operation-1',
      );
    },
  );

  it('maps typed lifecycle connection and quota refusals without changing the request', async () => {
    const test = restTransport();
    const client = createRestWebClient(test.sdk);
    const body = { name: 'Research' };
    const target = { type: 'sandbox', id: 'sandbox-1' };
    test.reply(
      {
        code: 'connection_required',
        detail: 'Connection required',
        connection_target: target,
        services: ['github'],
      },
      409,
    );
    test.reply(
      { code: 'sandbox_limit_reached', detail: 'Sandbox limit reached', limit: 2, live: 2 },
      429,
    );
    await expect(client.createAgentLifecycle!(body, options)).rejects.toMatchObject({
      status: 409,
      connection: { code: 'connection_required', target, services: ['github'] },
    });
    await expect(client.createAgentLifecycle!(body, options)).rejects.toMatchObject({
      status: 429,
      failure: {
        code: 'sandbox_limit_reached',
        limit: 2,
        live: 2,
      },
    });
    for (const [, init] of test.fetch.mock.calls) {
      expect(init?.body).toBe(JSON.stringify(body));
      expect(new Headers(init?.headers).get('Idempotency-Key')).toBe(options.idempotencyKey);
    }
  });

  it('preserves the typed credit recovery action through the Agent admission adapter', async () => {
    const test = restTransport();
    const client = createRestWebClient(test.sdk);
    const billing = 'https://identity.example/billing';
    test.reply(
      {
        code: 'insufficient_credits',
        detail: 'Add credits before starting new work.',
        recovery_actions: ['top_up'],
        top_up_url: billing,
      },
      402,
    );

    const recovery = client.createAgentLifecycle!({ name: 'Research' }, options).catch(
      creditStopRecoveryPage,
    );
    await expect(recovery).resolves.toBe(billing);
  });
});
