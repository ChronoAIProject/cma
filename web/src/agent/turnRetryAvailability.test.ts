import { expect, it, vi } from 'vitest';
import { AGENT_DETAIL } from '../test/agent';
import { workspaceFixture } from '../test/hierarchy';
import { controller } from './AgentSurface.fixture';
import type { AgentController } from './controllerTypes';
import { noInput, stopUnavailable } from './live';
import type { Delivery, InputMessage } from './live/input';
import { turnTimeoutFixture } from './turnTimeout.fixture';
import { turnRetryAvailable } from './turnRetryAvailability';

const ready = () =>
  controller({
    status: 'ready',
    detail: AGENT_DETAIL,
    workspace: workspaceFixture(),
    conversation: turnTimeoutFixture(),
  });
const waiting: InputMessage = {
  id: 'cmd_queued',
  text: 'Keep queued',
  delivery: {
    phase: 'accepted',
    commandId: 'cmd_queued',
    waiting: { responseId: 'resp_queued', revision: 1, place: 0 },
  },
};
const own = (delivery: Delivery): InputMessage => ({
  id: 'key-1',
  text: 'Hello',
  request: { kind: 'message' },
  delivery,
});
const holding = (...messages: InputMessage[]) => ({ input: { ...noInput, messages } });

it('allows local preparation only with a ready authorized history and usable draft', () => {
  expect(turnRetryAvailable(ready(), true)).toBe(true);
  expect(turnRetryAvailable(ready(), false)).toBe(false);
  expect(
    turnRetryAvailable(ready(), true, {
      content: '',
      attachments: [],
      setContent: vi.fn(),
      setAttachments: vi.fn(),
      setMessage: vi.fn(),
      recoveryBlocked: true,
    }),
  ).toBe(false);
  expect(turnRetryAvailable(ready(), true, undefined, true)).toBe(false);
});

it.each([
  { pending: 'restart' },
  { pendingControl: true },
  { controlBaselineReady: false },
  { inputAvailability: { allowed: false, notice: 'The previous turn is not safe to reuse.' } },
  holding(own({ phase: 'sending' })),
  holding(own({ phase: 'unconfirmed' })),
  holding(own({ phase: 'checking' })),
  holding(own({ phase: 'accepted', commandId: 'cmd_1' })),
  holding(waiting),
  { listUnreadable: true },
] satisfies Partial<AgentController>[])(
  'does not prepare over uncertain/admitted work or a server gate %#',
  (overrides) => {
    const state = { ...ready(), ...overrides };
    expect(turnRetryAvailable(state, true)).toBe(false);
    for (const command of [state.messages.send, state.messages.act, state.messages.change])
      expect(command).not.toHaveBeenCalled();
  },
);

it('is there when the only message left can start nothing any more', () => {
  const state = { ...ready(), ...holding(own({ phase: 'refused' })) };
  expect(turnRetryAvailable(state, true)).toBe(true);
});

it.each(['loading', 'unavailable'] as const)('waits for complete history when %s', (history) => {
  const original = ready();
  if (original.state.status !== 'ready') throw new Error('Fixture must be ready');
  const state = {
    ...original,
    state: {
      ...original.state,
      historyLoading: history === 'loading',
      historyUnavailable: history === 'unavailable',
    },
  };
  expect(turnRetryAvailable(state, true)).toBe(false);
});

it('allows local review after terminal removes the active response control binding', () => {
  expect(
    turnRetryAvailable(
      { ...ready(), controlsUnavailable: true, stop: stopUnavailable('unbound') },
      true,
    ),
  ).toBe(true);
});
