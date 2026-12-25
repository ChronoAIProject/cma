import { describe, expect, it } from 'vitest';
import type { SandboxRuntimeObservation } from '../../sandbox/parkedRuntimeUpdate';
import { sandboxStart, startsNext, waitsForSandbox, type SandboxStart } from './nextMessage';

const failedStart: SandboxRuntimeObservation = {
  status: 'paused',
  lifecycle: {
    result: {
      state: 'failed',
      code: 'sandbox_revive_timeout',
      operationId: 'operation-1',
      continuing: false,
      actions: ['observe'],
    },
  },
};
const after = (...readings: readonly SandboxRuntimeObservation[]) =>
  readings.reduce<SandboxStart | undefined>((before, now) => sandboxStart(now, before), undefined);

describe('the Sandbox of a waiting message', () => {
  it.each([
    ['active', 'running'],
    ['provisioning', 'starting'],
    ['reviving', 'starting'],
    ['rotating', 'starting'],
    ['pausing', 'paused'],
    ['paused', 'paused'],
    ['failed', 'gone'],
    ['retiring', 'gone'],
    ['retired', 'gone'],
  ] as const)('is, while its status is %s, %s', (status, expected) => {
    expect(sandboxStart({ status })).toBe(expected);
  });

  it('has not started until it runs, however often the server tries again', () => {
    expect(after({ status: 'paused' }, { status: 'reviving' })).toBe('starting');
    expect(after({ status: 'reviving' }, failedStart)).toBe('start-failed');
    expect(after(failedStart, { status: 'reviving' })).toBe('start-failed');
    expect(after(failedStart, { status: 'reviving' }, failedStart, { status: 'reviving' })).toBe(
      'start-failed',
    );
    expect(after(failedStart, { status: 'reviving' }, { status: 'active' })).toBe('running');
    expect(after(failedStart, { status: 'active' }, { status: 'reviving' })).toBe('starting');
  });

  it('is only paused if what failed was an update', () => {
    const operationId = 'operation-1';
    const result = {
      ...failedStart.lifecycle!.result!,
      operationId,
      code: 'runtime_update_parked',
    };
    expect(sandboxStart({ status: 'paused', lifecycle: { result } })).toBe('paused');
    expect(sandboxStart({ status: 'active', lifecycle: { result } })).toBe('running');
  });

  it('is named in the list until the message can run', () => {
    expect(waitsForSandbox('paused')).toBe('Waiting for the Sandbox to start.');
    expect(waitsForSandbox('start-failed')).toBe('The Sandbox did not start. Trying again.');
    for (const other of ['running', 'starting', 'gone'] as const)
      expect(waitsForSandbox(other)).toBeUndefined();
  });
});

it('runs next only if no reply goes on and the Sandbox runs or starts', () => {
  const starts: string[] = [];
  for (const reply of ['none', 'running', 'stopping', 'unknown'] as const)
    for (const sandbox of ['running', 'starting', 'paused', 'start-failed', 'gone'] as const) {
      expect(startsNext({ reply, sandbox, editing: true })).toBe(false);
      if (startsNext({ reply, sandbox, editing: false })) starts.push(`${reply}, ${sandbox}`);
    }
  expect(starts).toEqual([
    'none, running',
    'none, starting',
    'stopping, running',
    'stopping, starting',
  ]);
});
