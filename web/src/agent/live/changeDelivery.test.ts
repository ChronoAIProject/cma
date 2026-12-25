import { createClient } from '@cma/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { IdentityChangedError } from '../transport/identity';
import { changeMessage, repeatChange, type ChangeServer } from './changeDelivery';
import { noInput, onScreen, savedInput } from './input';
import { inputService, refusal, STARTED_AT } from './inputService.fixture';
import { InputStore } from './InputStore';
import { changeServer } from './messageServer';

beforeEach(() => void vi.useFakeTimers({ toFake: ['Date'], now: STARTED_AT }));
afterEach(() => void vi.useRealTimers());

/** A message of another tab waits, and this page has the list of the server. */
function waiting() {
  const service = inputService();
  const message = service.admitElsewhere('Hello');
  const { responsesV2 } = createClient({ fetch: service.fetch });
  const write = vi.fn();
  const store = new InputStore(
    { read: () => savedInput(noInput), write },
    () => 'sign-in-1',
    () => false,
  );
  const list = () =>
    store.report({
      type: 'queue',
      rows: [
        {
          commandId: 'cmd_1',
          responseId: 'resp_1',
          revision: message.revision,
          text: message.text,
        },
      ],
    });
  list();
  const check = vi.fn(async () => {});
  const server: ChangeServer = { ...changeServer(responsesV2, 'agt_1'), check };
  return {
    service,
    message,
    store,
    write,
    list,
    check,
    edit: (key: string, text: string) =>
      changeMessage(store, server, { key, commandId: 'cmd_1', text }),
    remove: (key: string) => changeMessage(store, server, { key, commandId: 'cmd_1' }),
    repeat: (key: string, nextKey = 'next') => repeatChange(store, server, key, nextKey),
    changes: () => store.state().changes,
    texts: () => onScreen(store.state()).waiting.map(({ text }) => text),
    sent: () =>
      service.requests.map(({ request, key, body }) => [request.split('/').at(-1), key, body]),
  };
}

it('changes the text of the message at the revision that the page has', async () => {
  const page = waiting();
  await page.edit('edit-1', 'Better');
  await page.edit('edit-2', 'Best');
  expect(page.texts()).toEqual(['Best']);
  expect(page.changes()).toEqual([]);
  expect(page.sent()).toEqual([
    [
      'queued-input',
      'key-1',
      { source_command_id: 'cmd_1', expected_command_revision: 1, text: 'Better' },
    ],
    [
      'queued-input',
      'key-2',
      { source_command_id: 'cmd_1', expected_command_revision: 2, text: 'Best' },
    ],
  ]);
});

it('takes the message out of the list', async () => {
  const page = waiting();
  await page.remove('remove-1');
  expect(page.texts()).toEqual([]);
  expect(page.store.state().messages).toEqual([]);
  expect(page.service.received()).toEqual(['Hello (cancelled)']);
  // A list that was read before the removal does not bring it back.
  page.list();
  expect(page.texts()).toEqual([]);
});

it.each([
  ['arrived', true],
  ['never arrived', false],
])('repeats the identical request for a person if the first one %s', async (_, admitted) => {
  const page = waiting();
  page.service.state.changes.push({ admitted, heard: 'connection lost' });
  await page.edit('edit-1', 'Better');
  expect(page.changes()).toMatchObject([{ key: 'edit-1', text: 'Better', phase: 'unconfirmed' }]);
  expect(page.sent()).toHaveLength(1);
  await page.repeat('edit-1');
  expect(page.changes()).toEqual([]);
  expect(page.texts()).toEqual(['Better']);
  const [first, second] = page.sent();
  expect(second).toEqual(first);
  expect(page.message.revision).toBe(2);
});

it('says so if somebody else has changed the message, and applies nothing', async () => {
  const page = waiting();
  page.service.editElsewhere(page.message, 'Mine');
  await page.edit('edit-1', 'Better');
  expect(page.changes()).toMatchObject([{ key: 'edit-1', text: 'Better', phase: 'refused' }]);
  expect(page.changes()[0]!.reason).toBeUndefined();
  expect(page.message.text).toBe('Mine');
});

it('does not know what became of it while the server cannot tell', async () => {
  const page = waiting();
  page.service.start(page.message);
  await page.remove('remove-1');
  expect(page.changes()).toMatchObject([{ key: 'remove-1', phase: 'refused' }]);
  const other = waiting();
  other.service.state.changes.push({
    admitted: false,
    heard: refusal(409, 'queued_input_conflict'),
  });
  await other.edit('edit-1', 'Better');
  expect(other.changes()).toMatchObject([{ phase: 'unconfirmed' }]);
  other.service.state.changes.push({
    admitted: false,
    heard: refusal(422, 'idempotency_key_reused'),
  });
  await other.repeat('edit-1');
  expect(other.changes()).toMatchObject([{ phase: 'unknown' }]);
  // The usual sentence for this answer speaks about sending a message again.
  const removal = waiting();
  removal.service.state.changes.push({
    admitted: false,
    heard: refusal(409, 'agent_command_key_conflict'),
  });
  await removal.remove('remove-1');
  expect(removal.changes()).toMatchObject([{ phase: 'unknown' }]);
  expect(removal.changes()[0]!.reason).toBeUndefined();
});

it('waits for the time that the server named', async () => {
  const page = waiting();
  page.service.state.changes.push({
    admitted: false,
    heard: refusal(503, 'response_unavailable', 40),
  });
  await page.edit('edit-1', 'Better');
  expect(page.changes()).toMatchObject([{ phase: 'unconfirmed', retryAt: STARTED_AT + 40_000 }]);
  vi.setSystemTime(STARTED_AT + 39_999);
  await page.repeat('edit-1');
  expect(page.sent()).toHaveLength(1);
  vi.setSystemTime(STARTED_AT + 40_000);
  await page.repeat('edit-1');
  expect(page.texts()).toEqual(['Better']);
});

it('stays at its message, with the reason, and can go out anew, if its first request never left the page', async () => {
  const page = waiting();
  page.check.mockRejectedValueOnce(new Error('The account could not be read.'));
  await page.edit('edit-1', 'Better');
  expect(page.changes()).toMatchObject([
    {
      key: 'edit-1',
      text: 'Better',
      phase: 'refused',
      reason: 'The account could not be read.',
      anew: true,
    },
  ]);
  expect(page.sent()).toEqual([]);
  page.store.report({ type: 'change-discarded', key: 'edit-1' });

  page.check.mockRejectedValueOnce(new Error('The account could not be read.'));
  await page.remove('remove-1');
  expect(page.changes()).toMatchObject([
    { key: 'remove-1', phase: 'refused', reason: 'The account could not be read.' },
  ]);

  page.service.state.changes.push({ admitted: true, heard: 'connection lost' });
  await page.edit('edit-2', 'Better');
  page.check.mockRejectedValueOnce(new Error('The account could not be read.'));
  await page.repeat('edit-2');
  // The first request may have arrived.
  expect(page.changes()).toMatchObject([{ key: 'edit-2', phase: 'unconfirmed' }]);
});

it('stays also if its message has gone on before it could leave the page', async () => {
  const page = waiting();
  page.check.mockImplementationOnce(async () => {
    page.store.report({ type: 'queue', rows: [] });
    throw new Error('The account could not be read.');
  });
  await page.edit('edit-1', 'Better');
  expect(page.changes()).toMatchObject([{ key: 'edit-1', text: 'Better', phase: 'refused' }]);
});

it.each([
  [429, 'rate_limited', 40, 'Too many requests'],
  [403, 'response_forbidden', undefined, undefined],
  [404, 'response_not_found', undefined, undefined],
])(
  'can go out anew after %i, which is not about the message',
  async (status, code, wait, reason) => {
    const page = waiting();
    page.service.state.changes.push({ admitted: false, heard: refusal(status, code, wait) });
    await page.edit('edit-1', 'Better');
    const [change] = page.changes();
    const retryAt = wait && STARTED_AT + wait * 1000;
    expect(change).toMatchObject({ key: 'edit-1', phase: 'refused', anew: true });
    expect(change!.retryAt).toBe(retryAt);
    if (reason) expect(change!.reason).toContain(reason);
    if (retryAt) {
      await page.repeat('edit-1', 'edit-2');
      expect(page.sent()).toHaveLength(1);
      vi.setSystemTime(retryAt);
    }
    await page.repeat('edit-1', 'edit-2');
    expect(page.changes()).toEqual([]);
    expect(page.texts()).toEqual(['Better']);
    const [first, second] = page.sent();
    expect(second![1]).not.toBe(first![1]);
  },
);

it.each([
  [422, 'invalid_queued_input_request'],
  [413, 'request_too_large'],
])('cannot go out anew with a text that the server does not take (%i)', async (status, code) => {
  const page = waiting();
  page.service.state.changes.push({ admitted: false, heard: refusal(status, code) });
  await page.edit('edit-1', 'Better');
  const [change] = page.changes();
  expect(change!.reason).toBeTruthy();
  expect(change!.anew).toBeUndefined();
  await page.repeat('edit-1', 'edit-2');
  expect(page.sent()).toHaveLength(1);
});

it.each([400, 422])('says nothing about the text after another refusal (%i)', async (status) => {
  const page = waiting();
  page.service.state.changes.push({ admitted: false, heard: refusal(status, 'x') });
  await page.edit('edit-1', 'Better');
  const [change] = page.changes();
  expect(change).toMatchObject({ phase: 'refused', anew: true });
  expect(change!.reason ?? '').not.toContain('text');
});

it('has a reason for a refusal whose code this page does not know', async () => {
  const reason = 'CMA didn’t take this change. Check the message, then try again.';
  const page = waiting();
  const heard = () => refusal(422, 'a_code_that_nobody_knows');
  page.service.state.changes.push({ admitted: false, heard: heard() });
  await page.edit('edit-1', 'Better');
  expect(page.changes()).toMatchObject([{ phase: 'refused', reason, anew: true }]);
  page.store.report({ type: 'change-discarded', key: 'edit-1' });
  page.service.state.changes.push({ admitted: false, heard: heard() });
  await page.remove('remove-1');
  expect(page.changes()).toMatchObject([{ key: 'remove-1', phase: 'refused', reason }]);
});

it('sends and keeps nothing for another account', async () => {
  const page = waiting();
  page.check.mockRejectedValue(new IdentityChangedError());
  await page.edit('edit-1', 'Better');
  expect(page.sent()).toEqual([]);
  expect(page.store.state()).toEqual(noInput);
});

it('is not taken if the browser cannot save it, or if the text is too long', () => {
  const page = waiting();
  expect(() => page.edit('edit-1', `${'ä'.repeat(128 * 1024)}.`)).toThrow('longer than 256 KB');
  page.write.mockImplementationOnce(() => {
    throw new Error('Full');
  });
  expect(() => page.edit('edit-1', 'Better')).toThrow(
    'Nothing was sent, because this browser can’t save it.',
  );
  expect(page.changes()).toEqual([]);
  expect(page.sent()).toEqual([]);
});

it('is not taken for a message that is locked or changes already', () => {
  const page = waiting();
  page.service.state.changes.push({ admitted: false, heard: 'nothing' });
  expect(page.edit('edit-1', 'Better')).toBeInstanceOf(Promise);
  expect(page.remove('remove-1')).toBeUndefined();

  const other = waiting();
  const row = { commandId: 'cmd_1', responseId: 'resp_1', revision: 1, text: 'Hello' };
  other.store.report({ type: 'queue', rows: [{ ...row, locked: true }] });
  expect(other.edit('edit-1', 'Better')).toBeUndefined();
  expect(other.sent()).toEqual([]);
});
