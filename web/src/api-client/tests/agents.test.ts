// @vitest-environment node
import { describe, expect, it, vi } from 'vitest';
import { ApiError, ProtocolError, RequestAborted, ValidationError } from '../index.js';
import {
  agent as snapshotAgent,
  durable,
  frame,
  harness as snapshotHarness,
  item as snapshotItem,
  json as snapshotResponse,
  page as snapshotPage,
  sse,
} from './agent-events-v2-fixtures.js';
import {
  agent,
  agentSummary,
  command,
  now,
  reference,
  resources,
  transport,
  workspace,
} from './resource-fixtures.js';

describe('Agent resource commands', () => {
  it.each([
    'starting',
    'ready',
    'working',
    'waiting_approval',
    'paused',
    'stopping',
    'stopped',
    'restarting',
    'deleting',
    'failed',
    'deleted',
  ])('decodes the canonical Agent status %s', async (status) => {
    const test = transport();
    const detail = { ...agent, status };
    test.answer(detail);
    expect(await test.client.agents.read(agent.id)).toEqual(detail);
  });

  it('refuses an unknown Agent status', async () => {
    const test = transport();
    test.answer({ ...agent, status: 'unknown' });
    await expect(test.client.agents.read(agent.id)).rejects.toBeInstanceOf(ProtocolError);
  });

  it('preserves optional pinned Sandbox Profile readability in Agent details', async () => {
    const test = transport();
    for (const readable of [true, false, undefined]) {
      const profile = {
        ...agent.sandbox.profile,
        ...(readable === undefined ? {} : { readable }),
      };
      const detail = { ...agent, sandbox: { ...agent.sandbox, profile } };
      test.answer(detail);
      expect((await test.client.agents.read(agent.id)).sandbox.profile).toStrictEqual(profile);
    }
  });

  it('recovers a never-ready Agent with a keyed bodyless request and exact response identity', async () => {
    const test = transport();
    const pending = { ...agent, status: 'starting' };
    for (let replay = 0; replay < 2; replay += 1) {
      test.answer(pending, 202);
      expect(await test.client.agents.recoverWorktree(agent.id, command)).toEqual(pending);
      const sent = test.calls.at(-1)!;
      expect(sent.url).toContain(`/api/v1/agents/${agent.id}/recover-worktree`);
      expect(sent.init.method).toBe('POST');
      expect(sent.init.body).toBeUndefined();
      expect(new Headers(sent.init.headers).get('idempotency-key')).toBe(command.idempotencyKey);
    }
    const count = test.calls.length;
    expect(() => test.client.agents.recoverWorktree(agent.id, { idempotencyKey: '' })).toThrow(
      ValidationError,
    );
    expect(test.calls).toHaveLength(count);
    test.answer({ ...pending, id: 'another-agent' }, 202);
    await expect(test.client.agents.recoverWorktree(agent.id, command)).rejects.toBeInstanceOf(
      ProtocolError,
    );
    test.answer(pending, 200);
    await expect(test.client.agents.recoverWorktree(agent.id, command)).rejects.toBeInstanceOf(
      ProtocolError,
    );
  });

  it('reads safe source categories and rejects mismatched, unknown or personal-only projections', async () => {
    const test = transport();
    for (const kind of ['manual', 'workspace_profile', 'trigger']) {
      const shared = { access: 'shared', agent_id: agent.id, origin: { type: kind } };
      test.answer(shared);
      expect(await test.client.agents.sourceAccessible(agent.id)).toEqual(shared);
      test.answer(shared);
      await expect(test.client.agents.source(agent.id)).rejects.toBeInstanceOf(ProtocolError);
    }
    const personal = {
      agent_id: agent.id,
      origin: { type: 'trigger', trigger_id: 'trg_one', launch_id: 'lch_one' },
    };
    test.answer(personal);
    expect(await test.client.agents.source(agent.id)).toEqual(personal);
    for (const malformed of [
      { access: 'shared', agent_id: 'other', origin: { type: 'manual' } },
      { access: 'future', agent_id: agent.id, origin: { type: 'manual' } },
      { access: 'shared', agent_id: agent.id, origin: { type: 'future' } },
      { agent_id: agent.id, origin: { type: 'trigger' } },
    ]) {
      test.answer(malformed);
      await expect(test.client.agents.sourceAccessible(agent.id)).rejects.toBeInstanceOf(
        ProtocolError,
      );
    }
  });

  it('lists organization scopes and typed shared summaries with encoded filters', async () => {
    const test = transport();
    const shared = {
      access: 'shared',
      id: 'agt_shared',
      status: 'ready',
      created_at: now,
      updated_at: now,
    };
    test.answer({ items: [agentSummary, shared], next: 'agt_shared' });
    expect(
      (await test.client.agents.listAccessible({ organization: 'org & scope', limit: 2 })).items,
    ).toEqual([agentSummary, shared]);
    expect(new URL(test.calls.at(-1)!.url).searchParams.get('organization')).toBe('org & scope');
    test.answer({ items: [{ ...shared, access: 'future' }] });
    await expect(test.client.agents.listAccessible({ organization: 'org' })).rejects.toBeInstanceOf(
      ProtocolError,
    );
    test.answer({ items: [{ id: 'org', role: 'viewer', display_name: 'Example' }] });
    expect((await test.client.resourceAccess.organizations()).items[0]?.role).toBe('viewer');
    expect(test.calls.at(-1)?.url).toContain('/api/v1/organizations');
    test.answer({ items: [{ id: 'org', role: 'future' }] });
    await expect(test.client.resourceAccess.organizations()).rejects.toBeInstanceOf(ProtocolError);
  });

  it('reads explicit shared detail without weakening personal detail or identity checks', async () => {
    const test = transport();
    const shared = {
      access: 'shared',
      id: agent.id,
      status: 'ready',
      created_at: now,
      updated_at: now,
    };
    test.answer(shared);
    expect(await test.client.agents.readAccessible(agent.id)).toEqual(shared);
    test.answer(agent);
    expect(await test.client.agents.readAccessible(agent.id)).toEqual(agent);
    test.answer(shared);
    await expect(test.client.agents.read(agent.id)).rejects.toBeInstanceOf(ProtocolError);
    for (const changed of [
      { ...shared, id: 'other' },
      { ...shared, access: 'future' },
      { ...shared, status: undefined },
      { ...shared, access: undefined },
    ]) {
      test.answer(changed);
      await expect(test.client.agents.readAccessible(agent.id)).rejects.toBeInstanceOf(
        ProtocolError,
      );
    }
    test.answer({
      items: [{ seq: 1, appended_at: now, kind: { type: 'access_redacted' } }],
      next: 1,
    });
    const page = await test.client.agents.events(agent.id, { limit: 1 });
    expect(page.items[0]?.kind.type).toBe('access_redacted');
    expect(page.next).toBe(1);
  });
  it('reads Trigger provenance and shortcuts without admitting any command and checks Agent identity', async () => {
    const test = transport();
    const source = {
      agent_id: agent.id,
      origin: { type: 'trigger', trigger_id: 'trg_example', launch_id: 'lch_example' },
      trigger: {
        public_id: 'pub_example',
        title: 'Example',
        revision: 2,
        quick_messages: [
          { name: 'Introduce', description: 'Project introduction', text: 'Explain this project' },
        ],
      },
    };
    test.answer(source);
    expect(await test.client.agents.source(agent.id)).toEqual(source);
    expect(test.calls.at(-1)?.url).toContain(`/agents/${agent.id}/source`);
    expect(test.calls.at(-1)?.init.method).toBe('GET');
    test.answer({ ...source, agent_id: 'agt_foreign' });
    await expect(test.client.agents.source(agent.id)).rejects.toBeInstanceOf(ProtocolError);
  });
  it('lists, reads and creates an Agent with pinned profile and optional first message', async () => {
    const test = transport();
    test.answer({ items: [agentSummary], next: 'next&' });
    expect(
      (
        await test.client.agents.list({
          sandbox: 'sandbox 1',
          workspace: 'workspace&1',
          status: 'ready',
          cursor: 'cursor?',
          limit: 1,
        })
      ).items,
    ).toEqual([agentSummary]);
    const params = new URL(test.calls.at(-1)!.url).searchParams;
    expect(Object.fromEntries(params)).toEqual({
      sandbox: 'sandbox 1',
      workspace: 'workspace&1',
      status: 'ready',
      cursor: 'cursor?',
      limit: '1',
    });
    test.answer(agent);
    expect(await test.client.agents.read(agent.id)).toEqual(agent);
    const body = {
      agent_profile: reference,
      title: 'Review',
      first_message: 'Inspect the changes.',
    };
    test.answer(agent, 201);
    expect(await test.client.agents.create(workspace.id, body, command)).toEqual(agent);
    expect(test.calls.at(-1)?.url).toContain(`/workspaces/${workspace.id}/agents`);
    expect(JSON.parse(String(test.calls.at(-1)?.init.body))).toEqual(body);
  });

  it('sends every operation exactly once with an explicit command key', async () => {
    const test = transport();
    test.answer({ queued: true }, 202);
    expect(await test.client.agents.input(agent.id, { text: 'Review' }, command)).toEqual({
      queued: true,
    });
    test.answer(undefined, 202);
    await test.client.agents.steer(agent.id, { text: 'Focus on tests' }, command);
    await test.client.agents.interrupt(agent.id, command);
    await test.client.agents.answerApproval(
      agent.id,
      'request/with ?#',
      { decision: 'allow' },
      command,
    );
    expect(test.calls.at(-1)?.url).toContain('/approvals/request%2Fwith%20%3F%23');
    await test.client.agents.stop(agent.id, { reason: 'owner' }, command);
    await test.client.agents.delete(agent.id, command);
    expect(test.calls.map(({ init }) => init.method)).toEqual([
      'POST',
      'POST',
      'POST',
      'POST',
      'POST',
      'DELETE',
    ]);
    for (const call of test.calls) {
      expect(new Headers(call.init.headers).get('idempotency-key')).toBe(command.idempotencyKey);
      expect(new Headers(call.init.headers).get('x-request-id')).toBe(command.requestId);
      expect(call.init.credentials).toBe('include');
    }
    expect(test.fetch).toHaveBeenCalledTimes(6);
  });

  it('retains explicit delivery errors without generating new keys or retrying', async () => {
    const test = transport();
    for (const code of ['idempotency_in_flight', 'idempotency_recovery_required']) {
      test.answer({ status: 409, code, detail: 'The operation has not settled' }, 409);
      await expect(
        test.client.agents.input(agent.id, { text: 'Review' }, command),
      ).rejects.toMatchObject({ status: 409, code });
    }
    expect(test.fetch).toHaveBeenCalledTimes(2);
    expect(test.calls.map(({ init }) => new Headers(init.headers).get('idempotency-key'))).toEqual([
      command.idempotencyKey,
      command.idempotencyKey,
    ]);
  });

  it('replays Agent creation with the same identity and exposes payload mismatch', async () => {
    const test = transport();
    const request = { name: 'Original', workspace_id: workspace.id };
    const pending = { id: 'original-operation', status: 'provisioning' };
    test.answer(pending, 202);
    expect(await test.client.agents.createLifecycle(request, command)).toEqual(pending);
    expect(await test.client.agents.createLifecycle(request, command)).toEqual(pending);

    const mismatch = { status: 422, code: 'idempotency_key_reused', detail: 'Input changed' };
    test.answer(mismatch, 422);
    await expect(
      test.client.agents.createLifecycle({ ...request, name: 'Changed' }, command),
    ).rejects.toMatchObject({ status: 422, code: 'idempotency_key_reused' });

    const terminal = { status: 409, code: 'original_code', detail: 'Recorded failure' };
    test.answer(terminal, 409);
    for (let replay = 0; replay < 2; replay += 1) {
      await expect(test.client.agents.createLifecycle(request, command)).rejects.toMatchObject({
        status: 409,
        code: 'original_code',
      });
    }
    expect(test.calls).toHaveLength(5);
    for (const { url, init } of test.calls) {
      expect(url).toMatch(/\/api\/v1\/agents$/);
      expect(new Headers(init.headers).get('idempotency-key')).toBe(command.idempotencyKey);
    }
    expect(test.calls[1]?.init.body).toBe(test.calls[0]?.init.body);
    expect(test.calls[4]?.init.body).toBe(test.calls[0]?.init.body);
  });

  it.each([
    [202, { id: 'original-operation', status: 'queued' }],
    [202, { id: 'original-operation', status: 'running' }],
    [202, { id: 'original-operation', status: 'waiting_for_connection' }],
    [200, { id: 'original-operation', status: 'ready', agent_id: agent.id }],
  ] as const)(
    'replays the recorded Agent admission HTTP %s receipt %j',
    async (status, receipt) => {
      const test = transport();
      const request = { name: 'Original', workspace_id: workspace.id };
      test.answer(receipt, status);
      for (let replay = 0; replay < 2; replay += 1) {
        expect(await test.client.agents.createLifecycle(request, command)).toEqual(receipt);
      }
      expect(test.calls).toHaveLength(2);
      expect(test.calls[1]?.init.body).toBe(test.calls[0]?.init.body);
      expect(new Headers(test.calls[1]?.init.headers).get('idempotency-key')).toBe(
        command.idempotencyKey,
      );
    },
  );

  it('exposes a recorded Agent creation failure on same-key replays', async () => {
    const test = transport();
    const request = { name: 'Original', workspace_id: workspace.id };
    const terminal = { id: 'original-operation', status: 'failed', error: 'Recorded failure' };
    test.answer(terminal, 409);
    for (let replay = 0; replay < 2; replay += 1) {
      await expect(test.client.agents.createLifecycle(request, command)).rejects.toMatchObject({
        name: 'ApiError',
        status: 409,
        message: terminal.error,
      });
    }
    expect(test.calls).toHaveLength(2);
  });

  it('exposes quota details on a recorded Agent creation failure', async () => {
    const test = transport();
    const terminal = {
      id: 'original-operation',
      status: 'failed',
      error: 'Recorded quota refusal',
      failure: { code: 'sandbox_limit_reached', limit: 2, live: 2 },
    };
    test.answer(terminal, 429);
    await expect(
      test.client.agents.createLifecycle({ name: 'Original', workspace_id: workspace.id }, command),
    ).rejects.toMatchObject({
      name: 'ApiError',
      status: 429,
      message: terminal.error,
      code: terminal.failure.code,
      extensions: terminal,
    });
  });

  it('preserves retry metadata when a proxy throttles Agent creation without a problem document', async () => {
    const test = transport();
    test.fetch.mockResolvedValueOnce(
      new Response('<p>Throttled</p>', {
        status: 429,
        headers: { 'retry-after': '3', 'x-request-id': 'proxy-throttle' },
      }),
    );
    await expect(
      test.client.agents.createLifecycle({ name: 'Original', workspace_id: workspace.id }, command),
    ).rejects.toMatchObject({
      name: 'ApiError',
      status: 429,
      retryAfterMs: 3000,
      requestId: 'proxy-throttle',
    });
  });

  it.each([
    [202, { status: 'unknown' }],
    [202, { status: 'ready', agent_id: agent.id }],
    [200, { status: 'queued' }],
    [200, { status: 'ready' }],
    [200, { status: 'ready', agent_id: 42 }],
  ] as const)('refuses malformed Agent admission HTTP %s receipt %j', async (status, fields) => {
    const test = transport();
    test.answer({ id: 'original-operation', ...fields }, status);
    await expect(
      test.client.agents.createLifecycle({ name: 'Original', workspace_id: workspace.id }, command),
    ).rejects.toBeInstanceOf(ProtocolError);
  });

  it('rejects invalid command keys before sending and cancelled calls without fetching', async () => {
    const test = transport();
    for (const idempotencyKey of ['', 'two words', '\n', 'a'.repeat(256), '\u0080']) {
      expect(() => test.client.agents.interrupt(agent.id, { idempotencyKey })).toThrow(
        ValidationError,
      );
    }
    expect(() => test.client.agents.read('..')).toThrow(ValidationError);
    expect(() => test.client.agents.read('\ud800')).toThrow(ValidationError);
    const controller = new AbortController();
    controller.abort();
    await expect(
      test.client.agents.read(agent.id, { signal: controller.signal }),
    ).rejects.toBeInstanceOf(RequestAborted);
    expect(test.fetch).not.toHaveBeenCalled();
  });
});

describe('Agent durable projections', () => {
  it('keeps Agent snapshot and stream cursors over events hidden from replay', async () => {
    const { api, fetch } = snapshotHarness();
    const statusChange = { type: 'status_changed', from: 'stopping', to: 'stopped' };
    const page = {
      ...snapshotPage(),
      items: [snapshotItem(1), snapshotItem(2, statusChange)],
    };
    fetch.mockResolvedValueOnce(snapshotResponse(page));
    expect(await api.snapshot(snapshotAgent)).toEqual(page);

    const hidden = durable(3);
    const visible = durable(4, statusChange);
    const eventType = 'cma.agent.event';
    fetch.mockResolvedValueOnce(
      sse(frame(eventType, hidden, hidden.cursor) + frame(eventType, visible, visible.cursor)),
    );
    const onEvent = vi.fn();
    const onCursor = vi.fn();
    await api.events(snapshotAgent, {
      afterCursor: page.through_cursor,
      follow: false,
      onEvent,
      onCursor,
    });
    expect(onEvent.mock.calls).toEqual([
      [{ type: eventType, data: hidden }],
      [{ type: eventType, data: visible }],
    ]);
    expect(onCursor.mock.calls).toEqual([[hidden.cursor], [visible.cursor]]);

    for (const hiddenKind of [
      { type: 'work_completed', step: 'close_process' },
      {
        type: 'work_failed',
        step: 'close_process',
        failure: { class: 'runtime', detail: 'Fixture failure' },
      },
      {
        type: 'initial_preparation_failed',
        stage: 'add_worktree',
        failure: { class: 'runtime', detail: 'Fixture diagnostic' },
      },
    ]) {
      fetch.mockResolvedValueOnce(
        snapshotResponse({ ...page, items: [snapshotItem(1, hiddenKind)] }),
      );
      await expect(api.snapshot(snapshotAgent)).rejects.toThrow(/type/);
    }
  });

  it('uses lifecycle status transitions to track Stop, Restart and Delete', async () => {
    const test = transport();
    const transitions = [
      ['ready', 'stopping'],
      ['stopping', 'stopped'],
      ['stopped', 'restarting'],
      ['restarting', 'ready'],
      ['stopped', 'deleting'],
      ['deleting', 'deleted'],
    ];
    const items = transitions.map(([from, to], index) => ({
      seq: index + 1,
      appended_at: now,
      kind: { type: 'status_changed', from, to },
    }));
    test.answer({ items });
    expect(await test.client.agents.events(agent.id)).toEqual({ items });

    for (const kind of [
      { type: 'work_step_completed', step: 'close_process' },
      {
        type: 'initial_preparation_failed',
        stage: 'add_worktree',
        failure: { class: 'runtime', detail: 'Fixture diagnostic' },
      },
    ]) {
      test.answer({ items: [{ ...items[0], kind }] });
      await expect(test.client.agents.events(agent.id)).rejects.toBeInstanceOf(ProtocolError);
    }
  });

  it('refuses missing or malformed chronological transcript messages', async () => {
    const test = transport();
    const message = { sequence: 2, role: 'user', content: 'Review', appended_at: now };
    for (const messages of [
      undefined,
      [{ ...message, sequence: 0 }],
      [{ ...message, role: 'system' }],
      [{ ...message, appended_at: null }],
    ]) {
      test.answer({
        agent_id: agent.id,
        through_seq: 2,
        turns: [
          {
            turn_sequence: 1,
            started_at: now,
            owner_message: 'Review',
            agent_messages: [],
            messages,
            outcome: { type: 'active' },
          },
        ],
      });
      await expect(test.client.agents.transcript(agent.id)).rejects.toBeInstanceOf(ProtocolError);
    }
  });

  it('decodes typed event pages, transcript outcomes, usage and nullable resource measurements', async () => {
    const test = transport();
    const events = {
      items: [{ seq: 1, appended_at: now, kind: { type: 'turn_started', turn_sequence: 1 } }],
      next: 1,
    };
    test.answer(events);
    expect(await test.client.agents.events(agent.id, { after: 0, limit: 1 })).toEqual(events);
    expect(test.calls.at(-1)?.url).toContain('/events?after=0&limit=1');
    const outcomes = [
      { type: 'active' },
      { type: 'completed', at: now },
      { type: 'failed', at: now, failure: { class: 'runtime', detail: 'Unavailable' } },
      { type: 'interrupted', at: now },
    ];
    const transcript = {
      agent_id: agent.id,
      through_seq: 8,
      turns: outcomes.map((outcome, index) => ({
        turn_sequence: index + 1,
        started_at: now,
        owner_message: 'Review',
        agent_messages: ['Reviewed'],
        messages: [
          { sequence: 2, role: 'user', content: 'Review', appended_at: now },
          { sequence: 3, role: 'assistant', content: 'Reviewed', appended_at: now },
          { sequence: 5, role: 'user', content: 'Check the boundary', appended_at: now },
        ],
        outcome,
      })),
    };
    test.answer(transcript);
    expect(await test.client.agents.transcript(agent.id)).toEqual(transcript);
    const usage = {
      agent_id: agent.id,
      through_seq: 8,
      input_tokens: 10,
      output_tokens: 20,
      context_used: 30,
    };
    test.answer(usage);
    expect(await test.client.agents.usage(agent.id)).toEqual(usage);
    test.answer(resources);
    expect(await test.client.agents.resources(agent.id)).toEqual(resources);
    test.answer({ ...resources, cpu_usage_usec: 0, memory_bytes_used: 1024 });
    expect(await test.client.agents.resources(agent.id)).toMatchObject({
      cpu_usage_usec: 0,
      memory_bytes_used: 1024,
    });
  });

  it('rejects wrong identities, unsafe counts, malformed events and unexpected response bodies', async () => {
    const test = transport();
    test.answer(resources);
    await expect(test.client.agents.resources('other')).rejects.toBeInstanceOf(ProtocolError);
    test.answer({ ...resources, uptime_ms: Number.MAX_SAFE_INTEGER + 1 });
    await expect(test.client.agents.resources(agent.id)).rejects.toBeInstanceOf(ProtocolError);
    test.answer({ items: [{ seq: 1, appended_at: now, kind: { type: 'invented_event' } }] });
    await expect(test.client.agents.events(agent.id)).rejects.toBeInstanceOf(ProtocolError);
    test.answer({ queued: 'true' }, 202);
    await expect(
      test.client.agents.input(agent.id, { text: 'Review' }, command),
    ).rejects.toBeInstanceOf(ProtocolError);
    test.answer({}, 202);
    await expect(test.client.agents.interrupt(agent.id, command)).rejects.toBeInstanceOf(
      ProtocolError,
    );
    test.answer(undefined, 200);
    await expect(test.client.agents.delete(agent.id, command)).rejects.toThrow(/expected HTTP 202/);
    test.answer({ status: 404, code: 'not_found', detail: 'Agent not found' }, 404);
    await expect(test.client.agents.read(agent.id)).rejects.toBeInstanceOf(ApiError);
  });
});
