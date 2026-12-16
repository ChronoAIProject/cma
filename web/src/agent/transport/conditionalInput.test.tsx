import { act, renderHook, waitFor } from '@testing-library/react';
import { beforeEach, expect, it, vi } from 'vitest';
import { useAgentController } from '../controller';
import {
  accepted,
  binding,
  completedInputReceipt,
  harness,
  item,
  json,
  page,
} from './controller.fixture';
import { observation } from './controls.fixture';
import { agentTransportJournal } from './journal';

beforeEach(() => sessionStorage.clear());

const draft = 'Continue from this Turn.\nKeep this line.';
const target = { response_id: 'resp_original', command_id: 'cmd_original', turn_sequence: 3 };
const expected = { input: draft, stream: true, after_turn_sequence: 3 };
const key = (init?: RequestInit) => new Headers(init?.headers).get('idempotency-key');

function setup(recovery?: Parameters<typeof harness>[1]) {
  const h = harness(sessionStorage, recovery);
  h.snapshot.mockImplementation(async () =>
    json(
      page(
        [
          item(1, { type: 'turn_started', turn_sequence: 1 }, binding),
          item(2, { type: 'turn_completed', turn_sequence: 1 }),
          item(3, { type: 'turn_started', turn_sequence: 3 }, target),
        ],
        3,
      ),
    ),
  );
  h.observe.mockResolvedValue(
    json({ ...observation('resp_original', 3, 10, 'cmd_original'), target_active: false }),
  );
  const open = () => renderHook(() => useAgentController(h.client, 'agt_1'));
  return { ...h, open };
}

it.each([
  ['superseded Turn', 409, 'agent_command_not_admissible'],
  ['older server', 422, 'responses_field_unsupported'],
] as const)('keeps the draft when a conditional append is refused: %s', async (_, status, code) => {
  const h = setup();
  h.post.mockImplementation(async (init) =>
    JSON.parse(String(init?.body)).after_turn_sequence === 3
      ? json(
          {
            error: {
              code,
              message: 'Conditional input refused',
              type: 'invalid_request_error',
              param: status === 422 ? 'after_turn_sequence' : null,
            },
          },
          status,
        )
      : accepted(),
  );
  const view = h.open();
  await waitFor(() => expect(view.result.current.inputAvailability.allowed).toBe(true));
  const acceptedDraft = vi.fn();
  const refused = vi.fn();
  await act(() =>
    view.result.current.interruptWithMessage!(draft, acceptedDraft, undefined, refused),
  );
  expect(h.post).toHaveBeenCalledOnce();
  expect(JSON.parse(String(h.post.mock.lastCall![0]?.body))).toEqual(expected);
  expect(acceptedDraft).not.toHaveBeenCalled();
  expect(refused).toHaveBeenCalledOnce();
  expect(view.result.current.pendingMessage).toBeUndefined();
  expect(h.interrupt).not.toHaveBeenCalled();
});

function unsupported() {
  return json(
    {
      error: {
        type: 'invalid_request_error',
        code: 'responses_field_unsupported',
        message: 'Unsupported field',
        param: 'after_turn_sequence',
      },
    },
    422,
  );
}

it('keeps uncertain admission pending when an older replica handles the automatic receipt lookup', async () => {
  const h = setup({ enabled: true, delay: () => 0 });
  h.post.mockRejectedValueOnce(new TypeError('Reply lost'));
  h.inputReceipt.mockImplementation(async () => unsupported());
  const view = h.open();
  await waitFor(() => expect(view.result.current.inputAvailability.allowed).toBe(true));
  const refused = vi.fn();
  await act(() => view.result.current.interruptWithMessage!(draft, undefined, undefined, refused));
  expect(h.post).toHaveBeenCalledOnce();
  expect(h.inputReceipt).toHaveBeenCalled();
  expect(refused).not.toHaveBeenCalled();
  expect(view.result.current.actionError).toContain('awaiting confirmation');
  const sent = h.post.mock.lastCall![0];
  expect(agentTransportJournal(sessionStorage, 'alice', 'agt_1').read()).toMatchObject({
    key: key(sent),
    afterTurnSequence: 3,
    state: 'pending',
  });
});

it('recovers the guarded body and key across reload without changing its predecessor', async () => {
  const h = setup();
  h.post.mockRejectedValueOnce(new TypeError('Reply lost'));
  const first = h.open();
  await waitFor(() => expect(first.result.current.inputAvailability.allowed).toBe(true));
  await act(() => first.result.current.interruptWithMessage!(draft));
  const sent = h.post.mock.lastCall![0];
  expect(JSON.parse(String(sent?.body))).toEqual(expected);
  const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
  expect(journal.read()).toMatchObject({ key: key(sent), afterTurnSequence: 3, state: 'pending' });
  expect(() => journal.retain(draft)).toThrow('different message');
  expect(() => journal.retain(draft, undefined, 4)).toThrow('different message');
  first.unmount();

  const second = h.open();
  await waitFor(() => expect(second.result.current.inputAvailability.allowed).toBe(true));
  const beforeRecovery = h.inputReceipt.mock.calls.length;
  h.inputReceipt.mockResolvedValueOnce(unsupported());
  await act(() => second.result.current.recoverPending!());
  expect(journal.read()).toMatchObject({ key: key(sent), afterTurnSequence: 3, state: 'pending' });
  expect(h.post).toHaveBeenCalledOnce();
  h.inputReceipt.mockResolvedValueOnce(completedInputReceipt());
  await act(() => second.result.current.recoverPending!());
  expect(h.inputReceipt.mock.calls.length).toBeGreaterThanOrEqual(beforeRecovery + 2);
  for (const [lookup] of h.inputReceipt.mock.calls) {
    expect(key(lookup)).toBe(key(sent));
    expect(lookup?.body).toBe(sent?.body);
  }
  expect(journal.read()).toMatchObject({ state: 'accepted', afterTurnSequence: 3 });
  expect(h.post).toHaveBeenCalledOnce();
});
