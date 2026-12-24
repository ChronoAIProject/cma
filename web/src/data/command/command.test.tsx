import { ApiError, TransportError } from '@cma/client';
import { QueryClientProvider } from '@tanstack/react-query';
import { act, fireEvent, render, renderHook, screen } from '@testing-library/react';
import { useState, type ReactNode } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { unavailableClient, type CmaWebClient } from '../../api/client';
import { CmaReadScope } from '../../api/context';
import { AuthContextProvider, useAuth } from '../../auth/context';
import type { AuthProvider } from '../../auth/types';
import { PUBLIC_USER } from '../../test/public';
import { fundingRefusal, fundingState } from '../../test/sandboxFunding';
import { CommandFeedback } from '../../ui/CommandFeedback';
import { QueryIdentityProvider } from '../QueryIdentityProvider';
import { createQueryClient } from '../queryClient';
import { SandboxFundingContext } from '../sandboxStanding';
import { deferred } from '../testing/deferred.test-support';
import { openCommands } from './openCommands';
import type { Refused } from './attempt';
import { defineCommand, type Attempt, type CommandSpec, type Kept } from './spec';
import { useCommand } from './useCommand';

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
  find: (_client: CmaWebClient, target: string, text: string, { since }: { since: number }) =>
    find(target, text, since),
};
/** Its result can be read. */
const addNote = defineCommand({ ...definition, name: 'test.add-note', settle: look });
/** Nothing shows its result, but the server honours its key. */
const mailNote = defineCommand({
  ...definition,
  name: 'test.mail-note',
  outcome: 'the note was mailed',
  settle: { by: 'repeat' },
});
/** The server repeats every answer for the same key, for 24 hours. */
const storedNote = defineCommand({
  ...definition,
  name: 'test.stored-note',
  keepsErrors: true,
  settle: look,
});
const paidNote = defineCommand({
  ...definition,
  name: 'test.paid-note',
  settle: look,
  spends: true,
});

const SAFE = 'Trying again repeats the same request, so this cannot happen twice.';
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
) {
  const { result, unmount } = renderHook(() => useCommand(command, target, onDone, onRefused), {
    wrapper: Page,
  });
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
  find.mockRejectedValueOnce(lost()).mockResolvedValueOnce({ id: 'note-1' });
  await note.check();
  expect(note.now).toMatchObject({
    state: 'uncertain',
    message: 'The status could not be read, so it is not clear whether the note was added.',
    check: expect.any(Function),
  });
  await note.check();
  expect(note.now).toMatchObject({ state: 'done', message: 'The note was added.' });
  expect(onDone).toHaveBeenCalledExactlyOnceWith({ id: 'note-1' }, 'Hello', true);
  expect(send).toHaveBeenCalledOnce();
  // The time is that of the command, less the difference between two clocks.
  expect(find.mock.calls).toEqual([
    ['doc-1', 'Hello', 940_000],
    ['doc-1', 'Hello', 940_000],
  ]);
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
    message: `There is no sign yet that the note was added. ${SAFE}`,
    repeat: expect.any(Function),
    clear: expect.any(Function),
  });
  expect(send).toHaveBeenCalledOnce();

  // This refusal is about the second request only. The first one can still have arrived.
  send.mockRejectedValueOnce(problem(403, 'forbidden'));
  await note.repeat();
  expect(note.now).toMatchObject({
    state: 'uncertain',
    message: `Your account does not have access to this. It is still not clear whether the note was added. ${SAFE}`,
    repeat: expect.any(Function),
  });
  // The next answer gets lost too, so a look comes first again.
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
      <span data-testid="state">{note.state}</span>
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
  find.mockRejectedValueOnce(busy()).mockResolvedValueOnce({ id: 'note-1' });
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
    expect(screen.getByRole('alert')).toHaveTextContent(/Check again after .*12:02:00.*UTC\.$/);
    await press(name);
    expect(calls()).toBe(2);
    await act(() => vi.advanceTimersByTimeAsync(60_000));
    await press(name);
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
  `${cause}, so it is not clear whether ${outcome}. Look at the notes of this document before you start again.`;
const KEY_TAKEN = 'CMA can no longer tell what became of this request';

it.each([
  ['a look finds nothing', addNote, 'the note was added', 1],
  ['nothing shows the result', mailNote, 'the note was mailed', 0],
])('leaves it to a person if the key is taken and %s', async (_case, command, outcome, looks) => {
  const note = open('doc-1', undefined, command);
  send.mockRejectedValueOnce(problem(409, 'idempotency_recovery_required'));
  await note.run('Hello');
  expect(find).toHaveBeenCalledTimes(looks);
  expect(note.now).toEqual({
    subject: 'Note',
    state: 'uncertain',
    input: 'Hello',
    message: undecided(KEY_TAKEN, outcome),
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
  const forgotten = undecided('CMA forgets a request after 24 hours');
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
  expect(note.now).toMatchObject({ message: forgotten, restart: expect.any(Function) });
  expect(send).toHaveBeenCalledTimes(2);

  // A look still finds an old result, and it ends the same way if there is none.
  note.restart();
  send.mockRejectedValueOnce(lost());
  await note.run('Hello');
  vi.setSystemTime(8 * day);
  await note.check();
  expect(note.now).toMatchObject({ message: forgotten, restart: expect.any(Function) });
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
  expect(note.now).toMatchObject({ state: 'uncertain', repeat: expect.any(Function) });
  await note.repeat();
  expect(note.now.state).toBe('done');
  expect(new Set(keys()).size).toBe(2);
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

  const reopened = open('doc-1');
  expect(reopened.now).toMatchObject({ state: 'uncertain', input: 'Hello' });
  expect(reopened.now.run).toBeUndefined();
  find.mockResolvedValueOnce({ id: 'note-1' });
  await list.check();
  expect(list.now).toMatchObject({ state: 'done', message: 'The note was added.' });
  expect(reopened.now.state).toBe('idle');
  expect(listed).toHaveBeenCalledOnce();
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

it('records the result of a command whose dialog closed before the answer', async () => {
  const answer = deferred<Note>();
  send.mockReturnValueOnce(answer.promise);
  const onDone = vi.fn();
  const dialog = open('doc-1', onDone);
  await dialog.run('Hello');
  dialog.close();
  const reopened = open();
  expect(reopened.now.state).toBe('sending');
  expect(reopened.now.run).toBeUndefined();
  await act(async () => answer.resolve({ id: 'note-1' }));
  expect(reopened.now.state).toBe('idle');
  expect(onDone).not.toHaveBeenCalled();
});

it('shows a refusal once if its dialog closed before the answer', async () => {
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
  expect(first.now).toMatchObject(refused);
  expect(second.now.state).toBe('idle');
  expect(open('doc-2').now.state).toBe('idle');
  first.close();
  expect(second.now.state).toBe('idle');
  expect(open().now.state).toBe('idle');

  // A component that is still there shows it at once. The next command ends it.
  await (
    await refuseLate('Too long')
  )();
  expect(second.now).toMatchObject(refused);
  await second.run('Short');
  expect(second.now.state).toBe('done');
  expect(onRefused).not.toHaveBeenCalled();
});

it('looks once, and says so everywhere, when two components show the question', async () => {
  send.mockRejectedValueOnce(lost());
  const one = open();
  const two = open();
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
  await act(async () => looks[1]!.resolve({ id: 'note-1' }));
  expect(one.now.state).toBe('done');
  expect(two.now.state).toBe('idle');
});

it('keeps a question for its own account and stops the request of an account that left', async () => {
  let user = { ...PUBLIC_USER, id: 'first' };
  const provider: AuthProvider = {
    current: async () => ({ status: 'authenticated', user }),
    signIn: vi.fn(),
    signOut: vi.fn(),
  };
  const signedIn = async () => {
    const view = renderHook(() => useCommand(addNote, 'doc-1'), {
      wrapper: ({ children }) => (
        <AuthContextProvider provider={provider}>
          <Page>{children}</Page>
        </AuthContextProvider>
      ),
    });
    await act(async () => undefined);
    return view;
  };
  send.mockImplementationOnce(
    (_target, _text, { signal }) =>
      new Promise((_resolve, reject) => {
        signal.addEventListener('abort', () => reject(signal.reason as Error));
      }),
  );
  const first = await signedIn();
  await act(async () => first.result.current.run?.('Hello'));
  expect(first.result.current.state).toBe('sending');
  first.unmount();
  await act(async () => openCommands(cache).changeAccount());

  user = { ...PUBLIC_USER, id: 'second' };
  const second = await signedIn();
  expect(second.result.current.state).toBe('idle');
  second.unmount();

  user = { ...PUBLIC_USER, id: 'first' };
  const returned = await signedIn();
  expect(returned.result.current).toMatchObject({ state: 'uncertain', input: 'Hello' });
});

it('stops the request of a person who signs in with another account', async () => {
  let user = { ...PUBLIC_USER, id: 'first' };
  const provider: AuthProvider = {
    current: async () => ({ status: 'authenticated', user }),
    signIn: vi.fn(),
    signOut: vi.fn(),
  };
  function Account({ children }: { readonly children: ReactNode }) {
    const { state } = useAuth();
    const id = state.status === 'authenticated' ? state.user.id : undefined;
    // `App` counts the accounts in the same way.
    const [scope, setScope] = useState({ id, epoch: 0 });
    if (id !== undefined && scope.id !== id) setScope({ id, epoch: scope.epoch + 1 });
    return (
      <QueryIdentityProvider epoch={scope.epoch}>
        {children}
      </QueryIdentityProvider>
    );
  }
  const page = (withNotes: boolean) => (
    <Page>
      <AuthContextProvider provider={provider}>
        <Account>{withNotes ? <Notes command={addNote} /> : null}</Account>
      </AuthContextProvider>
    </Page>
  );
  const view = render(page(true));
  const press = (name: string) =>
    act(async () => fireEvent.click(screen.getByRole('button', { name })));
  const signIn = async (id: string) => {
    user = { ...PUBLIC_USER, id };
    // The page reads the account again whenever somebody returns to it.
    await act(async () => fireEvent.focus(window));
  };
  const state = () => screen.getByTestId('state').textContent;
  await act(async () => undefined);

  send.mockImplementationOnce(
    (_target, _text, { signal }) =>
      new Promise((_resolve, reject) => {
        signal.addEventListener('abort', () => reject(signal.reason as Error));
      }),
  );
  await press('Add');
  expect(state()).toBe('sending');
  await signIn('second');
  expect(state()).toBe('idle');
  expect(send.mock.calls[0]![2].signal.aborted).toBe(true);

  // The second account is refused after its page closed, and leaves before anything shows that.
  const answer = deferred<Note>();
  send.mockReturnValueOnce(answer.promise);
  await press('Add');
  view.rerender(page(false));
  await act(async () => answer.reject(problem(422, 'note_too_long')));
  await signIn('first');
  view.rerender(page(true));
  expect(state()).toBe('uncertain');
  expect(screen.getByRole('button', { name: 'Check status: Note' })).toBeEnabled();
  await signIn('second');
  expect(state()).toBe('idle');
  expect(send).toHaveBeenCalledTimes(2);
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
  const kept = new Map<string, Kept<string>>();
  const write = vi.fn((target: string, sent: Kept<string>) => void kept.set(target, sent));
  const settle = vi.fn((target: string) => void kept.delete(target));
  const read = vi.fn((target: string) => kept.get(target));
  const keep = { read, write, settle, forget: (target: string) => void kept.delete(target) };
  const command = defineCommand({ ...definition, name: 'test.kept-note', settle: look, keep });
  return { kept, read, write, settle, keep, command };
}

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
      'The page was closed before an answer arrived, so it is not clear whether the note was added. Check the status before you try again.',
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
  expect(settle).toHaveBeenLastCalledWith('doc-1', expect.objectContaining(sent), {
    id: 'note-1',
  });

  const second = open('doc-1', undefined, command);
  expect(second.now.state).toBe('idle');
  await second.run('Again');
  second.close();
  await act(async () => answers[1]!.reject(problem(422)));
  expect(settle).toHaveBeenLastCalledWith('doc-1', expect.anything(), undefined);
  expect(kept.size).toBe(0);
});

it('uses the key that the input already has', async () => {
  const draft = defineCommand({
    ...definition,
    name: 'test.draft-note',
    settle: { by: 'repeat' },
    key: (text: string) => `draft-${text}`,
  });
  const note = open('doc-1', undefined, draft);
  send.mockRejectedValueOnce(lost());
  await note.run('one');
  await note.repeat();
  expect(keys()).toEqual(['draft-one', 'draft-one']);
});

it('forgets a kept command only when a person starts again', async () => {
  const { kept, settle, command } = keeping();
  const note = open('doc-1', undefined, command);
  send.mockRejectedValueOnce(problem(422, 'idempotency_key_reused'));
  await note.run('Hello');
  expect(note.now).toMatchObject({ state: 'uncertain', message: undecided(KEY_TAKEN) });
  // A page that loads now still asks.
  expect(kept.size).toBe(1);
  note.restart();
  expect(kept.size).toBe(0);
  expect(settle).not.toHaveBeenCalled();
});

it('does not take a record that it cannot read for a command that was never sent', async () => {
  const { kept, read, command } = keeping();
  kept.set('doc-1', { input: 'Lost', key: 'sent-before', sentAt: 0 });
  read.mockImplementationOnce(() => {
    throw new SyntaxError('Unreadable');
  });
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
  expect(keys()).not.toContain('sent-before');
});

it('does not compile a definition that would repeat a stored refusal or an unknown command', () => {
  const stored = { ...definition, name: 'test.wrong-note', keepsErrors: true } as const;
  // @ts-expect-error The server repeats an error for this key, so a repeat cannot settle it.
  defineCommand({ ...stored, settle: { by: 'repeat' } });
  // @ts-expect-error The next attempt after a stored refusal needs a new key.
  defineCommand({ ...stored, settle: look, key: (text: string) => text });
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
