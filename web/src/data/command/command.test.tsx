import { ApiError, ProtocolError, TransportError } from '@cma/client';
import { QueryClientProvider } from '@tanstack/react-query';
import { act, fireEvent, render, renderHook, screen } from '@testing-library/react';
import type { ReactNode } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { unavailableClient, type CmaWebClient } from '../../api/client';
import { CmaReadScope } from '../../api/context';
import { fundingRefusal, fundingState } from '../../test/sandboxFunding';
import { CommandFeedback } from '../../ui/CommandFeedback';
import { PresenceExitingContext } from '../../vocabulary/presence';
import { createQueryClient } from '../queryClient';
import { SandboxFundingContext } from '../sandboxStanding';
import { deferred } from '../testing/deferred.test-support';
import type { Refused } from './attempt';
import { defineCommand, type Attempt, type CommandSpec, type Kept, type Owner } from './spec';
import { useCommand } from './useCommand';

// Without the original module, because its own imports would load the real functions first.
vi.mock('../../auth/context', () => ({
  useAuthenticatedSubject: () => 'account-1',
  useIdentityUncertain: () => false,
  useSessionReadSignal: () => undefined,
}));

interface Note {
  readonly id: string;
}
const send = vi.fn<(target: string, text: string, attempt: Attempt) => Promise<Note>>();
const find = vi.fn<(target: string, text: string, since: number) => Promise<Note | undefined>>();
const definition = {
  subject: 'Note',
  outcome: 'the note was added',
  shownIn: 'the notes of this document',
  send: (_client: CmaWebClient, target: string, text: string, attempt: Attempt) =>
    send(target, text, attempt),
  codes: { final: ['notes_exhausted'], early: ['readers_unknown'] },
  refusals: { note_too_long: 'Shorten the note.', notes_exhausted: 'There is no room.' },
};
const look = {
  by: 'lookup' as const,
  find: async (_client: CmaWebClient, target: string, text: string, options: { since: number }) => {
    const value = await find(target, text, options.since);
    return value && { value };
  },
};
/** Its result can be read. */
const addNote = defineCommand({
  ...definition,
  name: 'test.add-note',
  keyLasts: 'forever',
  settle: look,
});
/** Nothing shows its result, but the server honours its key. */
const mailNote = defineCommand({
  ...definition,
  name: 'test.mail-note',
  outcome: 'the note was mailed',
  keyLasts: 'forever',
  settle: { by: 'repeat' },
});
/** The server repeats every answer for the same key, for 24 hours. */
const storedNote = defineCommand({
  ...definition,
  name: 'test.stored-note',
  keyLasts: '24 hours',
  settle: look,
});
/** The server ignores the key. */
const loudNote = defineCommand({
  ...definition,
  name: 'test.loud-note',
  keyLasts: 'never',
  settle: look,
});
const paidNote = defineCommand({
  ...definition,
  name: 'test.paid-note',
  keyLasts: 'forever',
  settle: look,
  spends: true,
});

const SAFE = 'Trying again repeats the same request, so this cannot happen twice.';
const LOOK_FIRST =
  'Look at the notes of this document before you start again. The result can take a few minutes to appear.';
const anyButton = expect.any(Function) as unknown;
const lost = () => new TransportError('No answer');
const problem = (status: number, code?: string, retryAfterMs?: number) =>
  new ApiError(status, 'Server detail', code, undefined, retryAfterMs);
const keys = () => send.mock.calls.map(([, , { key }]) => key);

let cache = createQueryClient();
function Page({ children }: { readonly children: ReactNode }) {
  return (
    <QueryClientProvider client={cache}>
      <CmaReadScope client={unavailableClient}>{children}</CmaReadScope>
    </QueryClientProvider>
  );
}

function open(
  target = 'doc-1',
  onDone?: (note: Note, text: string, doubted: boolean) => void,
  command: CommandSpec<string, Note> = addNote,
  onRefused?: (refusal: Refused, text: string) => void,
  onLate?: (note: Note) => void,
) {
  const { result, unmount } = renderHook(
    () => useCommand(command, target, { onDone, onRefused, onLate }),
    { wrapper: Page },
  );
  const press = (name: 'check' | 'repeat') =>
    act(async () => {
      const { current } = result;
      const action = current.state === 'uncertain' ? current[name] : undefined;
      if (!action) throw new Error(`The state ${current.state} does not offer ${name}.`);
      await action();
    });
  return {
    get now() {
      return result.current;
    },
    run: (text: string) => act(async () => result.current.run?.(text)),
    check: () => press('check'),
    repeat: () => press('repeat'),
    restart: () =>
      act(() => {
        const { current } = result;
        if (current.state !== 'uncertain' || !current.restart)
          throw new Error(`The state ${current.state} does not offer restart.`);
        current.restart();
      }),
    close: unmount,
  };
}

beforeEach(() => {
  cache = createQueryClient();
  send.mockReset().mockResolvedValue({ id: 'note-1' });
  find.mockReset().mockResolvedValue(undefined);
});
afterEach(() => {
  vi.useRealTimers();
});

it('sends one command for two quick presses and a new key for the next command', async () => {
  const answer = deferred<Note>();
  send.mockReturnValueOnce(answer.promise);
  const onDone = vi.fn();
  const note = open('doc-1', onDone);
  const { run } = note.now;
  await act(async () => {
    run?.('Hello');
    run?.('Hello');
  });
  expect(note.now).toMatchObject({ subject: 'Note', state: 'sending', input: 'Hello' });
  expect(note.now.run).toBeUndefined();
  await act(async () => answer.resolve({ id: 'note-1' }));
  expect(note.now).toMatchObject({ state: 'done', value: { id: 'note-1' }, message: undefined });
  expect(onDone).toHaveBeenCalledExactlyOnceWith({ id: 'note-1' }, 'Hello', false);

  await note.run('Hello');
  expect(send).toHaveBeenCalledTimes(2);
  expect(new Set(keys()).size).toBe(2);
});

it('looks for a lost result without sending anything', async () => {
  vi.useFakeTimers({ now: 1_000_000 });
  send.mockRejectedValueOnce(lost());
  const onDone = vi.fn();
  const note = open('doc-1', onDone);
  await note.run('Hello');
  expect(note.now).toEqual({
    subject: 'Note',
    state: 'uncertain',
    input: 'Hello',
    message:
      'No answer arrived, so it is not clear whether the note was added. Check the status before you try again.',
    check: expect.any(Function),
    clear: expect.any(Function),
  });
  expect(note.now.run).toBeUndefined();

  await act(() => vi.advanceTimersByTimeAsync(500_000));
  find.mockResolvedValueOnce({ id: 'note-1' });
  await note.check();
  expect(note.now).toMatchObject({ state: 'done', message: 'The note was added.' });
  expect(onDone).toHaveBeenCalledExactlyOnceWith({ id: 'note-1' }, 'Hello', true);
  expect(send).toHaveBeenCalledOnce();
  // The time is that of the command, less the difference between two clocks.
  expect(find.mock.calls).toEqual([['doc-1', 'Hello', 940_000]]);
});

it('offers the same request again after a look found nothing', async () => {
  send.mockRejectedValueOnce(lost());
  const note = open();
  await note.run('Hello');
  await note.check();
  expect(note.now).toEqual({
    subject: 'Note',
    state: 'uncertain',
    input: 'Hello',
    message: `There is no sign yet that the note was added. ${SAFE} ${LOOK_FIRST}`,
    repeat: expect.any(Function),
    restart: expect.any(Function),
    clear: expect.any(Function),
  });
  expect(send).toHaveBeenCalledOnce();

  // The server could not look at the second request. The first one can still have arrived.
  send.mockRejectedValueOnce(problem(503, 'request_budget_unavailable'));
  await note.repeat();
  expect(note.now).toMatchObject({
    state: 'uncertain',
    message: `CMA answered with an error, so it is not clear whether the note was added. ${LOOK_FIRST}`,
    check: expect.any(Function),
    restart: expect.any(Function),
  });
  expect(find).toHaveBeenCalledOnce();
  await note.check();
  send.mockRejectedValueOnce(lost());
  await note.repeat();
  expect(note.now).toMatchObject({ state: 'uncertain', check: expect.any(Function) });
  await note.check();
  await note.repeat();
  expect(note.now).toMatchObject({ state: 'done', message: 'The note was added.' });

  expect(send).toHaveBeenCalledTimes(4);
  expect(new Set(keys()).size).toBe(1);
  expect(send.mock.calls.map(([target, text]) => [target, text])).toEqual(
    Array(4).fill(['doc-1', 'Hello']),
  );
});

it('repeats the same request at once if nothing shows its result', async () => {
  send.mockRejectedValueOnce(lost()).mockRejectedValueOnce(problem(409, 'idempotency_in_flight'));
  const note = open('doc-1', undefined, mailNote);
  await note.run('Hello');
  expect(note.now).toEqual({
    subject: 'Note',
    state: 'uncertain',
    input: 'Hello',
    message: `No answer arrived, so it is not clear whether the note was mailed. ${SAFE}`,
    repeat: expect.any(Function),
    clear: expect.any(Function),
  });
  await note.repeat();
  expect(note.now).toMatchObject({
    state: 'uncertain',
    message: `CMA is still working on this, so it is not clear whether the note was mailed. ${SAFE}`,
    restart: undefined,
  });
  await note.repeat();
  expect(note.now).toMatchObject({ state: 'done', message: 'The note was mailed.' });
  expect(find).not.toHaveBeenCalled();
  expect(new Set(keys()).size).toBe(1);
  expect(send.mock.calls.every(([target, text]) => target === 'doc-1' && text === 'Hello')).toBe(
    true,
  );
});

it('gives a new command after a refusal', async () => {
  send.mockRejectedValueOnce(problem(422, 'note_too_long'));
  const note = open();
  await note.run('Too long');
  expect(note.now).toEqual({
    subject: 'Note',
    state: 'refused',
    code: 'note_too_long',
    details: {},
    input: 'Too long',
    message: 'Shorten the note.',
    run: expect.any(Function),
    clear: expect.any(Function),
  });
  await note.run('Short');
  expect(note.now.state).toBe('done');
  expect(new Set(keys()).size).toBe(2);
  expect(find).not.toHaveBeenCalled();
});

it('closes the question when a repeated request brings a refusal of the command', async () => {
  send.mockRejectedValueOnce(lost()).mockRejectedValueOnce(problem(409, 'workspace_name_conflict'));
  const note = open();
  await note.run('Hello');
  await note.check();
  await note.repeat();
  expect(note.now).toMatchObject({ state: 'refused', code: 'workspace_name_conflict' });
  await note.run('Again');
  expect(keys()[1]).toBe(keys()[0]);
  expect(keys()[2]).not.toBe(keys()[0]);
});

it('waits for the time that the server stated, and for no other', async () => {
  vi.useFakeTimers({ now: 0 });
  send.mockRejectedValueOnce(problem(503, 'admission_paused', 60_000));
  const note = open();
  await note.run('Hello');
  expect(note.now).toMatchObject({ state: 'refused', retryAt: 60_000 });
  expect(note.now.run).toBeUndefined();
  expect(note.now).toHaveProperty('message', expect.stringContaining('Try again after'));
  await act(() => vi.advanceTimersByTimeAsync(59_999));
  expect(note.now.run).toBeUndefined();
  await act(() => vi.advanceTimersByTimeAsync(1));

  // The server would repeat its stored refusal for the old key.
  send.mockRejectedValueOnce(problem(503, 'admission_paused'));
  await note.run('Hello');
  expect(new Set(keys()).size).toBe(2);
  expect(note.now).toMatchObject({ state: 'refused', run: expect.any(Function) });
  expect(note.now).toHaveProperty('message', expect.stringContaining('Wait a moment'));
});

function Notes({ command }: { readonly command: typeof addNote }) {
  const note = useCommand(command, 'doc-1');
  return (
    <>
      <button onClick={() => note.run?.('Hello')}>Add</button>
      <CommandFeedback command={note} />
    </>
  );
}

it.each([
  ['Check status: Note', addNote, /Check again after .*12:01:00.*UTC\.$/],
  ['Try again: Note', mailNote, /Try again after .*12:01:00.*UTC\.$/],
])('names the time while "%s" must wait', async (name, command, sentence) => {
  vi.useFakeTimers({ now: new Date('2026-12-01T12:00:00Z') });
  const busy = () => problem(503, 'temporarily_unavailable', 60_000);
  send.mockRejectedValueOnce(busy());
  // The look can be told to wait, too.
  find.mockRejectedValueOnce(busy());
  const calls = () => send.mock.calls.length + find.mock.calls.length;
  const press = (button: string) =>
    act(async () => fireEvent.click(screen.getByRole('button', { name: button })));
  render(<Notes command={command} />, { wrapper: Page });
  await press('Add');
  expect(screen.getByRole('alert')).toHaveTextContent(sentence);
  expect(screen.getByRole('button', { name })).toHaveAttribute('aria-disabled', 'true');
  await press(name);
  expect(calls()).toBe(1);

  await act(() => vi.advanceTimersByTimeAsync(60_000));
  await press(name);
  expect(calls()).toBe(2);
  if (command === addNote) {
    expect(screen.getByText(/Try again after .*12:02:00.*UTC\.$/)).toBeVisible();
    // This sends nothing, so it does not have to wait.
    const restart = screen.getByRole('button', { name: 'Start again: Note' });
    expect(restart).not.toHaveAttribute('aria-disabled');
    await press('Try again: Note');
    expect(calls()).toBe(2);
    await act(() => vi.advanceTimersByTimeAsync(60_000));
    await press('Try again: Note');
  }
  expect(screen.getByRole('status')).toHaveTextContent(/^The note was (added|mailed)\.$/);
});

it.each([
  ['a gateway answers with 502', () => problem(502)],
  ['a gateway answers with 504', () => problem(504)],
  ['the request times out', () => new DOMException('Timed out', 'TimeoutError')],
  ['the connection drops', lost],
])('keeps the key after an empty look if %s', async (_case, failure) => {
  const note = open('doc-1', undefined, storedNote);
  send.mockRejectedValueOnce(failure());
  await note.run('Hello');
  // CMA can still be working on the command, so nothing is looked up by itself.
  expect(find).not.toHaveBeenCalled();
  await note.check();
  expect(note.now).toMatchObject({ state: 'uncertain', repeat: expect.any(Function) });
  expect(note.now.run).toBeUndefined();
  await note.repeat();
  expect(note.now).toMatchObject({ state: 'done' });
  expect(send).toHaveBeenCalledTimes(2);
  expect(new Set(keys()).size).toBe(1);
});

it('looks for the result by itself when the server stored an error for the key', async () => {
  const failed = () => problem(503, 'temporarily_unavailable');
  const refused = {
    state: 'refused',
    message: 'CMA had a problem on its side. Try again in a moment.',
    run: expect.any(Function),
  };
  const note = open('doc-1', undefined, storedNote);
  send.mockRejectedValueOnce(failed());
  find.mockResolvedValueOnce({ id: 'note-9' });
  await note.run('Hello');
  expect(note.now).toMatchObject({ state: 'done', value: { id: 'note-9' } });

  send.mockRejectedValueOnce(failed());
  await note.run('Hello');
  expect(note.now).toMatchObject(refused);

  // The server repeats this error for the same key, so a later look also ends with a refusal.
  send.mockRejectedValueOnce(failed());
  find.mockRejectedValueOnce(lost());
  await note.run('Hello');
  expect(note.now).toMatchObject({ state: 'uncertain', check: expect.any(Function) });
  await note.check();
  expect(note.now).toMatchObject(refused);
  expect(send).toHaveBeenCalledTimes(3);
  expect(find).toHaveBeenCalledTimes(4);
  // Each refusal released its key.
  expect(new Set(keys()).size).toBe(3);
});

it('keeps the key after an error that the server did not store', async () => {
  const note = open();
  send.mockRejectedValueOnce(problem(503, 'temporarily_unavailable'));
  await note.run('Hello');
  expect(note.now).toMatchObject({
    state: 'uncertain',
    message:
      'CMA answered with an error, so it is not clear whether the note was added. Check the status before you try again.',
  });
  expect(find).not.toHaveBeenCalled();
  await note.check();
  await note.repeat();
  expect(note.now).toMatchObject({ state: 'done' });
  expect(new Set(keys()).size).toBe(1);
});

const undecided = (cause: string, outcome = 'the note was added') =>
  `${cause}, so it is not clear whether ${outcome}. ${LOOK_FIRST}`;
const KEY_TAKEN = 'CMA can no longer tell what became of this request';

const NO_SIGN = `There is no sign yet that the note was added. ${LOOK_FIRST}`;

it.each([
  ['a look finds nothing', addNote, NO_SIGN, anyButton, 1],
  ['nothing shows it', mailNote, undecided(KEY_TAKEN, 'the note was mailed'), undefined, 0],
])('repeats nothing if the key is taken and %s', async (_case, command, message, check, looks) => {
  const note = open('doc-1', undefined, command);
  send.mockRejectedValueOnce(problem(409, 'idempotency_recovery_required'));
  await note.run('Hello');
  expect(find).toHaveBeenCalledTimes(looks);
  expect(note.now).toEqual({
    subject: 'Note',
    state: 'uncertain',
    input: 'Hello',
    message,
    check,
    restart: expect.any(Function),
    clear: expect.any(Function),
  });
  // Another component offers the same way out, and none of them gives a new command before it.
  const other = open('doc-1', undefined, command);
  act(() => other.now.clear());
  expect(other.now.run).toBeUndefined();
  other.restart();
  expect(other.now).toMatchObject({ state: 'idle', message: 'You can start again now.' });
  expect(note.now.state).toBe('idle');
  expect(note.now).not.toHaveProperty('message');
  await note.run('Hello');
  expect(note.now.state).toBe('done');
  expect(new Set(keys()).size).toBe(2);
});

it('finds the result of a key that is taken', async () => {
  const note = open();
  send.mockRejectedValueOnce(problem(409, 'idempotency_recovery_required'));
  find.mockRejectedValueOnce(lost()).mockResolvedValueOnce({ id: 'note-1' });
  await note.run('Hello');
  expect(note.now).toMatchObject({ state: 'uncertain', check: expect.any(Function) });
  await note.check();
  expect(note.now).toMatchObject({ state: 'done', message: 'The note was added.' });
  expect(send).toHaveBeenCalledOnce();
});

it('does not repeat a request that the server has forgotten', async () => {
  const day = 24 * 60 * 60_000;
  vi.useFakeTimers({ now: 5 * day });
  const onlyLooks = { check: anyButton, restart: anyButton };
  const note = open('doc-1', undefined, storedNote);
  send.mockRejectedValueOnce(lost());
  await note.run('Hello');
  await note.check();
  vi.setSystemTime(6 * day - 2 * 60_000);
  send.mockRejectedValueOnce(lost());
  await note.repeat();
  await note.check();
  expect(note.now).toMatchObject({ repeat: expect.any(Function) });
  // The page stayed open. For the server, the same key is now a new command.
  vi.setSystemTime(6 * day);
  await note.repeat();
  expect(note.now).toMatchObject({ message: NO_SIGN, ...onlyLooks });
  expect(note.now).not.toHaveProperty('repeat');
  expect(send).toHaveBeenCalledTimes(2);

  // A look can still find an old result, so this button stays even if one look fails.
  note.restart();
  send.mockRejectedValueOnce(lost());
  await note.run('Hello');
  vi.setSystemTime(8 * day);
  find.mockRejectedValueOnce(lost());
  await note.check();
  expect(note.now).toMatchObject({
    message: undecided('The status could not be read'),
    ...onlyLooks,
  });
  expect(note.now).not.toHaveProperty('repeat');
  expect(send).toHaveBeenCalledTimes(3);

  // A key that the server never forgets stays good.
  const mail = open('doc-1', undefined, mailNote);
  send.mockRejectedValueOnce(lost());
  await mail.run('Hello');
  vi.setSystemTime(20 * day);
  await mail.repeat();
  expect(mail.now.state).toBe('done');
  expect(keys()[3]).toBe(keys()[4]);
});

it('starts a new command after a stored refusal has lost its reason', async () => {
  const note = open('doc-1', undefined, storedNote);
  send.mockRejectedValueOnce(lost());
  await note.run('Hello');
  await note.check();
  // The server repeats this for the old key, even after there is room again.
  send.mockRejectedValueOnce(problem(402, 'notes_exhausted'));
  await note.repeat();
  expect(note.now).toMatchObject({ state: 'refused', message: 'There is no room.' });
  await note.run('Hello');
  expect(note.now.state).toBe('done');
  expect(keys()[1]).toBe(keys()[0]);
  expect(keys()[2]).not.toBe(keys()[0]);
});

it('takes a refusal from before the look for the key for this attempt only', async () => {
  const note = open('doc-1', undefined, mailNote);
  const refusal = () => problem(400, 'readers_unknown');
  send
    .mockRejectedValueOnce(refusal())
    .mockRejectedValueOnce(lost())
    .mockRejectedValueOnce(refusal());
  await note.run('Hello');
  expect(note.now.state).toBe('refused');
  await note.run('Hello');
  await note.repeat();
  expect(note.now).toMatchObject({
    state: 'uncertain',
    message: `CMA did not accept this request. It is still not clear whether the note was mailed. ${SAFE} ${LOOK_FIRST}`,
  });
  note.restart();
  await note.run('Hello');
  expect(note.now.state).toBe('done');
  expect(new Set(keys()).size).toBe(3);
});

it.each([
  ['no list names its code', () => problem(409, 'notes_locked')],
  ['it can come from before and after the look for the key', () => problem(403, 'forbidden')],
  ['the server gives no reason', () => problem(500, 'internal_error')],
])('keeps both ways open if a repeated request is refused and %s', async (_case, refusal) => {
  send.mockRejectedValueOnce(lost()).mockRejectedValueOnce(refusal());
  const note = open();
  await note.run('Hello');
  await note.check();
  await note.repeat();
  expect(find).toHaveBeenCalledOnce();
  const both = { check: anyButton, restart: anyButton };
  expect(note.now).toMatchObject({ state: 'uncertain', ...both });
  expect(note.now.run).toBeUndefined();
  note.restart();
  await note.run('Hello');
  expect(note.now.state).toBe('done');
  expect(keys()[1]).toBe(keys()[0]);
  expect(keys()[2]).not.toBe(keys()[0]);
});

it('finds the note although the repeated request is refused', async () => {
  send.mockRejectedValueOnce(lost()).mockRejectedValueOnce(problem(409, 'notes_locked'));
  find.mockResolvedValueOnce(undefined).mockResolvedValueOnce({ id: 'note-1' });
  const note = open();
  await note.run('Hello');
  await note.check();
  await note.repeat();
  await note.check();
  expect(note.now).toMatchObject({ state: 'done', message: 'The note was added.' });
});

it.each([
  problem(503, 'identity_unavailable'),
  problem(503, 'activity_admission_unavailable'),
  problem(503, 'resource_request_unavailable'),
  problem(503, 'request_budget_unavailable'),
  problem(429, 'rate_limited'),
])('keeps the key after $code, because the request did not reach its command', async (answer) => {
  send.mockRejectedValueOnce(lost()).mockRejectedValueOnce(answer);
  const note = open('doc-1', undefined, storedNote);
  await note.run('Hello');
  await note.check();
  await note.repeat();
  expect(note.now).toMatchObject({ state: 'uncertain', check: expect.any(Function) });
  expect(note.now.run).toBeUndefined();
  await note.check();
  await note.repeat();
  expect(note.now.state).toBe('done');
  expect(new Set(keys()).size).toBe(1);
});

it.each([
  ['gone', () => problem(404, 'document_not_found')],
  ['closed to this account', () => problem(403, 'forbidden')],
  ['deleted', () => problem(410)],
  ['unreadable', () => new ProtocolError('Not a list')],
  ['out of reach', lost],
])('offers the same request again if the place to look is %s', async (_case, failure) => {
  send.mockRejectedValueOnce(lost());
  find.mockRejectedValueOnce(failure());
  const note = open();
  await note.run('Hello');
  await note.check();
  expect(note.now).toMatchObject({
    state: 'uncertain',
    message: `The status could not be read, so it is not clear whether the note was added. ${SAFE} ${LOOK_FIRST}`,
    restart: expect.any(Function),
  });
  await note.repeat();
  expect(note.now.state).toBe('done');
  expect(new Set(keys()).size).toBe(1);
});

it('never sends a request twice if the server ignores its key', async () => {
  send.mockRejectedValueOnce(lost());
  const note = open('doc-1', undefined, loudNote);
  await note.run('Hello');
  expect(note.now).toMatchObject({ state: 'uncertain', check: expect.any(Function) });
  expect(note.now).toHaveProperty('message', expect.not.stringContaining('cannot happen twice'));
  await note.check();
  expect(note.now).toMatchObject({
    state: 'uncertain',
    message: NO_SIGN,
    check: expect.any(Function),
    restart: expect.any(Function),
  });
  expect(note.now).not.toHaveProperty('repeat');
  expect(send).toHaveBeenCalledOnce();
});

it('confirms a command that has no value', async () => {
  const removeNote = defineCommand<string, void>({
    ...definition,
    name: 'test.remove-note',
    outcome: 'the note was removed',
    keyLasts: 'forever',
    send: async () => Promise.reject(lost()),
    settle: { by: 'lookup', find: async () => ({ value: undefined }) },
  });
  const onDone = vi.fn();
  const { result } = renderHook(() => useCommand(removeNote, 'note-1', { onDone }), {
    wrapper: Page,
  });
  await act(async () => result.current.run?.('note-1'));
  await act(async () => {
    if (result.current.state === 'uncertain') await result.current.check?.();
  });
  expect(result.current).toMatchObject({ state: 'done', message: 'The note was removed.' });
  expect(onDone).toHaveBeenCalledExactlyOnceWith(undefined, 'note-1', true);
});

it.each([
  ['a gateway answers', () => problem(502), 'An error arrived instead of an answer from CMA'],
  ['CMA answers', () => problem(500, 'internal_error'), 'CMA answered with an error'],
  ['the answer is unreadable', () => new ProtocolError('?'), 'This page could not read the answer'],
  ['nothing answers', lost, 'No answer arrived'],
])('says what arrived when %s', async (_case, failure, cause) => {
  send.mockRejectedValueOnce(failure());
  const note = open();
  await note.run('Hello');
  expect(note.now).toHaveProperty(
    'message',
    `${cause}, so it is not clear whether the note was added. Check the status before you try again.`,
  );
});

it('does not take an error of a gateway for the end of the command', async () => {
  send.mockRejectedValueOnce(problem(504));
  const note = open();
  await note.run('Hello');
  expect(note.now.state).toBe('uncertain');
  expect(find).not.toHaveBeenCalled();
});

it('keeps an open question after its dialog closed, for every component on the page', async () => {
  send.mockRejectedValueOnce(lost());
  const [closed, listed] = [vi.fn(), vi.fn()];
  const dialog = open('doc-1', closed);
  const list = open('doc-1', listed);
  await dialog.run('Hello');
  dialog.close();
  expect(list.now).toMatchObject({ state: 'uncertain', input: 'Hello' });
  expect(open('doc-2').now.state).toBe('idle');

  const [done, onLate] = [vi.fn(), vi.fn()];
  const reopened = open('doc-1', done, addNote, undefined, onLate);
  expect(reopened.now).toMatchObject({ state: 'uncertain', input: 'Hello' });
  expect(reopened.now.run).toBeUndefined();
  find.mockResolvedValueOnce({ id: 'note-1' });
  await list.check();
  // Both showed the question, so both say what became of it.
  const added = { state: 'done', message: 'The note was added.' };
  expect([list.now, reopened.now]).toEqual(Array(2).fill(expect.objectContaining(added)));
  expect(listed).toHaveBeenCalledOnce();
  expect(onLate).toHaveBeenCalledExactlyOnceWith({ id: 'note-1' });
  expect(done).not.toHaveBeenCalled();
  expect(closed).not.toHaveBeenCalled();
  expect(send).toHaveBeenCalledOnce();
});

it('forgets a refusal when its dialog closes', async () => {
  send.mockRejectedValueOnce(problem(422, 'note_too_long'));
  const dialog = open();
  await dialog.run('Too long');
  dialog.close();
  expect(open().now.state).toBe('idle');
});

it('shows a late success in every open component, until a person has read it', async () => {
  const answer = deferred<Note>();
  send.mockReturnValueOnce(answer.promise);
  const [onDone, onLate] = [vi.fn(), vi.fn()];
  const dialog = open('doc-1', onDone);
  await dialog.run('Hello');
  dialog.close();
  const reopened = open('doc-1', onDone, addNote, undefined, onLate);
  expect(reopened.now.state).toBe('sending');
  expect(reopened.now.run).toBeUndefined();
  await act(async () => answer.resolve({ id: 'note-1' }));
  const added = { state: 'done', value: { id: 'note-1' }, message: 'The note was added.' };
  expect(reopened.now).toMatchObject(added);
  // Its form can contain another note by now, so only `onLate` runs.
  expect(onDone).not.toHaveBeenCalled();
  expect(onLate).toHaveBeenCalledExactlyOnceWith({ id: 'note-1' });

  const onLateToo = vi.fn();
  const page = open('doc-1', onDone, addNote, undefined, onLateToo);
  expect(page.now).toMatchObject(added);
  expect(onLateToo).toHaveBeenCalledExactlyOnceWith({ id: 'note-1' });
  expect(onLate).toHaveBeenCalledOnce();
  // One of them can close, and the other still shows it.
  reopened.close();
  await act(async () => undefined);
  expect(page.now).toMatchObject(added);
  const list = open();
  act(() => page.now.clear());
  expect([page.now.state, list.now.state, open().now.state]).toEqual(['idle', 'idle', 'idle']);
});

it('keeps a success for the next component if nobody shows the command', async () => {
  send.mockRejectedValueOnce(lost());
  const looking = deferred<Note>();
  find.mockReturnValueOnce(looking.promise);
  const dialog = open();
  await dialog.run('Hello');
  await act(async () => {
    if (dialog.now.state === 'uncertain') void dialog.now.check?.();
  });
  dialog.close();
  await act(async () => looking.resolve({ id: 'note-1' }));
  expect(open('doc-2').now.state).toBe('idle');
  const onLate = vi.fn();
  const next = open('doc-1', undefined, addNote, undefined, onLate);
  expect(next.now).toMatchObject({ state: 'done', message: 'The note was added.' });
  expect(onLate).toHaveBeenCalledOnce();
  next.close();
  await act(async () => undefined);
  expect(open().now.state).toBe('idle');
  expect(send).toHaveBeenCalledOnce();
});

it('hands a result on if the dialog that asked is fading out', async () => {
  const answers = [deferred<Note>(), deferred<Note>()];
  for (const { promise } of answers) send.mockReturnValueOnce(promise);
  const onDone = vi.fn();
  let leaving = false;
  const dialog = renderHook(() => useCommand(addNote, 'doc-1', { onDone }), {
    wrapper: ({ children }) => (
      <PresenceExitingContext value={leaving}>
        <Page>{children}</Page>
      </PresenceExitingContext>
    ),
  });
  const list = open();
  for (const [answer, state] of [
    [() => answers[0]!.resolve({ id: 'note-1' }), 'done'],
    [() => answers[1]!.reject(problem(422, 'note_too_long')), 'refused'],
  ] as const) {
    leaving = false;
    dialog.rerender();
    await act(async () => dialog.result.current.run?.('Hello'));
    leaving = true;
    dialog.rerender();
    await act(async () => answer());
    expect(list.now.state).toBe(state);
    expect(dialog.result.current.state).toBe('idle');
  }
  expect(onDone).not.toHaveBeenCalled();
});

type Sending = ReturnType<typeof deferred<Note>>;
it.each([
  ['success', (sent: Sending) => sent.resolve({ id: 'note-1' }), 'done'],
  ['refusal', (sent: Sending) => sent.reject(problem(422, 'note_too_long')), 'refused'],
])('shows a waiting %s once if React runs the effects twice', async (_case, answer, state) => {
  const sent = deferred<Note>();
  send.mockReturnValueOnce(sent.promise);
  const dialog = open();
  await dialog.run('Hello');
  dialog.close();
  await act(async () => answer(sent));
  const onLate = vi.fn();
  // On the first render, React repeats effects only if `StrictMode` is outside of everything else.
  const { result } = renderHook(() => useCommand(addNote, 'doc-1', { onLate }), {
    wrapper: Page,
    reactStrictMode: true,
  });
  await act(async () => undefined);
  expect(result.current.state).toBe(state);
  expect(onLate).toHaveBeenCalledTimes(state === 'done' ? 1 : 0);
});

it('shows a late refusal everywhere, until all that showed it are gone', async () => {
  const onRefused = vi.fn();
  const refuseLate = async (text: string) => {
    const answer = deferred<Note>();
    send.mockReturnValueOnce(answer.promise);
    const dialog = open('doc-1', undefined, addNote, onRefused);
    await dialog.run(text);
    dialog.close();
    return () => act(async () => answer.reject(problem(422, 'note_too_long')));
  };
  const refused = { state: 'refused', input: 'Too long', message: 'Shorten the note.' };

  // Nobody shows the command when the answer comes.
  await (
    await refuseLate('Too long')
  )();
  const [first, second] = [open(), open()];
  expect([first.now, second.now]).toEqual(Array(2).fill(expect.objectContaining(refused)));
  expect(open('doc-2').now.state).toBe('idle');
  first.close();
  second.close();
  await act(async () => undefined);
  const [page, list] = [open(), open()];
  expect([page.now.state, list.now.state]).toEqual(['idle', 'idle']);

  // Components that are still there show it at once. The next command ends it for all of them.
  await (
    await refuseLate('Too long')
  )();
  expect([page.now, list.now]).toEqual(Array(2).fill(expect.objectContaining(refused)));
  await page.run('Short');
  expect([page.now.state, list.now.state]).toEqual(['done', 'idle']);
  expect(onRefused).not.toHaveBeenCalled();
});

it('looks once, and says so everywhere, when two components show the question', async () => {
  send.mockRejectedValueOnce(lost());
  const [onDone, onLate] = [vi.fn(), vi.fn()];
  const one = open('doc-1', onDone, loudNote, undefined, onLate);
  const two = open('doc-1', onDone, loudNote, undefined, onLate);
  await one.run('Hello');
  const looks = [deferred<Note>(), deferred<Note | undefined>()];
  find.mockReturnValueOnce(looks[0]!.promise).mockReturnValueOnce(looks[1]!.promise);
  const look = () =>
    act(async () => {
      for (const { now } of [one, two]) if (now.state === 'uncertain') void now.check?.();
    });
  await look();
  expect(find).toHaveBeenCalledOnce();
  expect([one.now, two.now]).toEqual(Array(2).fill(expect.objectContaining({ working: true })));
  await act(async () => looks[0]!.reject(lost()));
  expect(one.now).toMatchObject({ state: 'uncertain', working: undefined });

  await look();
  expect(find).toHaveBeenCalledTimes(2);
  // Nobody can give the question up while its answer is on its way.
  one.restart();
  expect(one.now).toMatchObject({ state: 'uncertain', working: true });
  await act(async () => looks[1]!.resolve({ id: 'note-1' }));
  const added = { state: 'done', message: 'The note was added.' };
  expect([one.now, two.now]).toEqual(Array(2).fill(expect.objectContaining(added)));
  // The one that asked is done, and the other one hears of it.
  expect(onDone).toHaveBeenCalledOnce();
  expect(onLate).toHaveBeenCalledOnce();
});

function openPaid(funding: ReturnType<typeof fundingState>) {
  return renderHook(() => useCommand(paidNote, 'doc-1'), {
    wrapper: ({ children }) => (
      <SandboxFundingContext value={funding}>
        <Page>{children}</Page>
      </SandboxFundingContext>
    ),
  }).result;
}

it('does not send paid work for an account that may not spend', async () => {
  const note = openPaid(fundingState('restricted'));
  await act(async () => note.current.run?.('Hello'));
  expect(note.current).toMatchObject({
    state: 'refused',
    message: 'Your account is restricted. Recheck billing status before trying again.',
  });
  expect(send).not.toHaveBeenCalled();
});

it('reports a billing refusal, so that the page can explain it', async () => {
  const funding = { ...fundingState('eligible'), reportRefusal: vi.fn() };
  const refusal = fundingRefusal(402);
  send.mockRejectedValueOnce(refusal);
  const note = openPaid(funding);
  await act(async () => note.current.run?.('Hello'));
  expect(funding.reportRefusal).toHaveBeenCalledExactlyOnceWith(refusal);
  expect(note.current).toMatchObject({ state: 'refused', run: expect.any(Function) });
});

it.each([
  ['the server refuses', () => fundingState('eligible'), 1, /^Your account is restricted\./],
  ['the page knows it first', () => fundingState('restricted'), 0, /^Your account is restricted\./],
  [
    'the page cannot check it',
    () => ({ ...fundingState('restricted'), unavailable: true }),
    0,
    /billing/i,
  ],
])(
  'explains a refusal by billing only while billing is on, if %s',
  async (_case, on, sent, why) => {
    send.mockRejectedValue(fundingRefusal(402));
    let funding = on();
    const view = renderHook(() => useCommand(paidNote, 'doc-1'), {
      wrapper: ({ children }) => (
        <SandboxFundingContext value={funding}>
          <Page>{children}</Page>
        </SandboxFundingContext>
      ),
    });
    await act(async () => view.result.current.run?.('Hello'));
    expect(send).toHaveBeenCalledTimes(sent);
    expect(view.result.current).toMatchObject({
      state: 'refused',
      message: expect.stringMatching(why),
    });
    funding = fundingState('off');
    view.rerender();
    const plain = expect.not.stringMatching(/billing|restricted/i);
    expect(view.result.current).toMatchObject({ state: 'refused', message: plain });
    await act(async () => view.result.current.run?.('Hello'));
    expect(view.result.current).toMatchObject({ state: 'refused', message: plain });

    // After a lost answer, the same refusal says nothing about the first request.
    const press = (name: 'check' | 'repeat') =>
      act(async () => {
        const { current } = view.result;
        if (current.state === 'uncertain') await current[name]?.();
      });
    send.mockRejectedValueOnce(lost());
    await act(async () => view.result.current.run?.('Hello'));
    await press('check');
    await press('repeat');
    expect(view.result.current).toMatchObject({ state: 'uncertain', message: plain });
    funding = fundingState('eligible');
    view.rerender();
    expect(view.result.current).toHaveProperty(
      'message',
      expect.stringMatching(/^Your account is restricted.* It is still not clear whether/),
    );
  },
);

it('tells the page what the server refused, and takes the message away on request', async () => {
  const onRefused = vi.fn();
  const note = open('doc-1', undefined, addNote, onRefused);
  send.mockRejectedValueOnce(
    new ApiError(422, 'Server detail', 'other', undefined, undefined, { field: 'text' }),
  );
  await note.run('Hello');
  const refusal = {
    state: 'refused',
    code: 'other',
    field: 'text',
    message: 'CMA did not accept this value. Change it and try again.',
  };
  expect(note.now).toMatchObject(refusal);
  expect(onRefused).toHaveBeenCalledExactlyOnceWith(expect.objectContaining(refusal), 'Hello');
  act(() => note.now.clear());
  expect(note.now.state).toBe('idle');
});

it('does not take away an open question or a time to wait', async () => {
  vi.useFakeTimers({ now: 0 });
  const note = open();
  send.mockRejectedValueOnce(problem(503, 'admission_paused', 60_000));
  await note.run('Hello');
  act(() => note.now.clear());
  expect(note.now).toMatchObject({ state: 'refused', retryAt: 60_000 });
  await act(() => vi.advanceTimersByTimeAsync(60_000));
  send.mockRejectedValueOnce(lost());
  await note.run('Hello');
  act(() => note.now.clear());
  expect(note.now.state).toBe('uncertain');
});

/** The browser keeps this one over a reload. */
function keeping() {
  const kept = new Map<string, Kept<string> | 'unreadable'>();
  const write = vi.fn(({ target }: Owner, sent: Kept<string>) => void kept.set(target, sent));
  const settle = vi.fn(({ target }: Owner) => void kept.delete(target));
  const read = ({ target }: Owner) => {
    const record = kept.get(target);
    if (record === 'unreadable') throw new SyntaxError('Unreadable');
    return record;
  };
  const forget = ({ target }: Owner) => void kept.delete(target);
  const command = defineCommand({
    ...definition,
    name: 'test.kept-note',
    keyLasts: 'forever',
    settle: look,
    keep: { read, write, settle, forget },
  });
  return { kept, write, settle, command };
}
const OWNER = { account: 'account-1', target: 'doc-1' };

it('asks after a reload about a command that was given before it', async () => {
  vi.useFakeTimers({ now: 5_000_000 });
  const { kept, command } = keeping();
  send.mockReturnValueOnce(new Promise(() => {}));
  const before = open('doc-1', undefined, command);
  await before.run('Hello');
  const [key] = keys();
  expect(kept.get('doc-1')).toMatchObject({ input: 'Hello', key, sentAt: 5_000_000 });

  before.close();
  cache = createQueryClient();
  await act(() => vi.advanceTimersByTimeAsync(1_000));
  const onDone = vi.fn();
  const after = open('doc-1', onDone, command);
  expect(after.now).toMatchObject({
    state: 'uncertain',
    input: 'Hello',
    message:
      'The page was closed before the result was known, so it is not clear whether the note was added. Check the status before you try again.',
  });
  expect(send).toHaveBeenCalledOnce();
  await after.check();
  expect(find).toHaveBeenCalledExactlyOnceWith('doc-1', 'Hello', 5_000_000 - 60_000);
  await after.repeat();
  expect(keys()).toEqual([key, key]);
  expect(onDone).toHaveBeenCalledExactlyOnceWith({ id: 'note-1' }, 'Hello', true);
  expect(kept.size).toBe(0);
});

it('does not send a command that the browser cannot keep', async () => {
  const { write, command } = keeping();
  write.mockImplementationOnce(() => {
    throw new DOMException('Storage denied');
  });
  const note = open('doc-1', undefined, command);
  await note.run('Hello');
  expect(note.now).toMatchObject({
    state: 'refused',
    message: expect.stringContaining('so it was not sent'),
  });
  expect(send).not.toHaveBeenCalled();
  await note.run('Hello');
  expect(note.now.state).toBe('done');
});

it('settles a kept command even if its page is gone', async () => {
  const { kept, settle, command } = keeping();
  const answers = [deferred<Note>(), deferred<Note>()];
  send.mockReturnValueOnce(answers[0]!.promise).mockReturnValueOnce(answers[1]!.promise);
  const first = open('doc-1', undefined, command);
  await first.run('Hello');
  const sent = kept.get('doc-1');
  first.close();
  await act(async () => answers[0]!.resolve({ id: 'note-1' }));
  expect(settle).toHaveBeenLastCalledWith(OWNER, expect.objectContaining(sent), {
    id: 'note-1',
  });

  const second = open('doc-1', undefined, command);
  expect(second.now).toMatchObject({ state: 'done', message: 'The note was added.' });
  await second.run('Again');
  second.close();
  await act(async () => answers[1]!.reject(problem(422)));
  expect(settle).toHaveBeenLastCalledWith(OWNER, expect.anything(), undefined);
  expect(kept.size).toBe(0);
});

it('leaves the record alone if another tab has replaced it', async () => {
  const { kept, settle, command } = keeping();
  const other = { input: 'From the other tab', key: 'other', sentAt: 1 };
  const note = open('doc-1', undefined, command);
  const answer = deferred<Note>();
  send.mockReturnValueOnce(answer.promise);
  await note.run('Hello');
  kept.set('doc-1', other);
  await act(async () => answer.resolve({ id: 'note-1' }));
  expect(note.now.state).toBe('done');
  expect(settle).not.toHaveBeenCalled();

  send.mockRejectedValueOnce(problem(422, 'idempotency_key_reused'));
  await note.run('Hello');
  kept.set('doc-1', other);
  note.restart();
  expect(kept.get('doc-1')).toBe(other);
});

it('uses the key that the input already has', async () => {
  const draft = defineCommand({
    ...definition,
    name: 'test.draft-note',
    keyLasts: 'forever',
    settle: { by: 'repeat' },
    key: (text: string) => `draft-${text}`,
  });
  const note = open('doc-1', undefined, draft);
  send.mockRejectedValueOnce(lost());
  await note.run('one');
  await note.repeat();
  expect(keys()).toEqual(['draft-one', 'draft-one']);

  // After "Start again", the old key would only bring the same question back.
  send.mockRejectedValueOnce(problem(409, 'idempotency_recovery_required'));
  await note.run('two');
  note.restart();
  note.close();
  const next = open('doc-1', undefined, draft);
  await next.run('two');
  expect(next.now.state).toBe('done');
  await next.run('three');
  expect(keys()).toEqual([
    'draft-one',
    'draft-one',
    'draft-two',
    expect.not.stringContaining('draft'),
    'draft-three',
  ]);
});

it('forgets a kept command only when a person starts again', async () => {
  const { kept, settle, command } = keeping();
  const note = open('doc-1', undefined, command);
  send.mockRejectedValueOnce(problem(422, 'idempotency_key_reused'));
  await note.run('Hello');
  expect(note.now).toMatchObject({ state: 'uncertain', message: NO_SIGN });
  // A page that loads now still asks.
  expect(kept.size).toBe(1);
  note.restart();
  expect(kept.size).toBe(0);
  expect(settle).not.toHaveBeenCalled();
});

it('does not take a record that it cannot read for a command that was never sent', async () => {
  const { kept, command } = keeping();
  kept.set('doc-1', 'unreadable');
  const note = open('doc-1', undefined, command);
  expect(note.now).toEqual({
    subject: 'Note',
    state: 'uncertain',
    message: undecided('This browser cannot read its record of an earlier request'),
    restart: expect.any(Function),
    clear: expect.any(Function),
  });
  note.restart();
  expect(kept.size).toBe(0);
  await note.run('Hello');
  expect(note.now.state).toBe('done');
});

it('does not compile a definition that would repeat a stored refusal or an unknown command', () => {
  const stored = { ...definition, name: 'test.wrong-note', keyLasts: '24 hours' } as const;
  // @ts-expect-error The server repeats an error for this key, so a repeat cannot settle it.
  defineCommand({ ...stored, settle: { by: 'repeat' } });
  // @ts-expect-error The next attempt after a stored refusal needs a new key.
  defineCommand({ ...stored, settle: look, key: (text: string) => text });
  const unkeyed = { ...stored, keyLasts: 'never' } as const;
  // @ts-expect-error The same request again would be a second command.
  defineCommand({ ...unkeyed, settle: { by: 'repeat' } });
  // @ts-expect-error A definition has to say how long the server knows the key.
  defineCommand({ ...definition, name: 'test.silent-note', settle: look });
  const secret = { ...definition, name: 'test.secret-note', keyLasts: 'forever' } as const;
  const once = { ...secret, settle: { by: 'repeat' }, onlyCopy: true } as const;
  const { keep } = keeping().command;
  // @ts-expect-error The browser must not store a value that exists only once, such as a secret.
  defineCommand({ ...once, keep });
  expect(defineCommand(once).onlyCopy).toBe(true);
  expect(defineCommand({ ...stored, settle: look }).name).toBe('test.wrong-note');
});

it('passes on what the server said beside the code', async () => {
  const note = open();
  const details = { services: ['api-github'] };
  send.mockRejectedValueOnce(
    new ApiError(422, 'Server detail', 'connection_required', undefined, undefined, details),
  );
  await note.run('Hello');
  expect(note.now).toMatchObject({ state: 'refused', code: 'connection_required', details });
});

it('gives no command from a page that is gone', async () => {
  const note = open();
  const late = note.now.run;
  note.close();
  await act(async () => late?.('Hello'));
  expect(send).not.toHaveBeenCalled();
});
