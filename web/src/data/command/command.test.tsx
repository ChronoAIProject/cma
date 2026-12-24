import { ApiError, TransportError } from '@cma/client';
import { QueryClientProvider } from '@tanstack/react-query';
import { act, fireEvent, render, renderHook, screen } from '@testing-library/react';
import type { ReactNode } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { unavailableClient } from '../../api/client';
import { CmaReadScope } from '../../api/context';
import { AuthContextProvider } from '../../auth/context';
import type { AuthProvider } from '../../auth/types';
import { PUBLIC_USER } from '../../test/public';
import { fundingRefusal, fundingState } from '../../test/sandboxFunding';
import { CommandFeedback } from '../../ui/CommandFeedback';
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
/** Its result can be read. */
const addNote = defineCommand({
  name: 'test.add-note',
  subject: 'Note',
  outcome: 'the note was added',
  send: (_client, target, text: string, attempt) => send(target, text, attempt),
  settle: { by: 'lookup', find: (_client, target, text, { since }) => find(target, text, since) },
  refusals: { note_too_long: 'Shorten the note.' },
});
/** Nothing shows its result, but the server honours its key. */
const mailNote = defineCommand({
  ...addNote,
  name: 'test.mail-note',
  outcome: 'the note was mailed',
  settle: { by: 'repeat' },
});
/** The server repeats an error for the same key. */
const storedNote = defineCommand({ ...addNote, name: 'test.stored-note', keepsErrors: true });
const paidNote = defineCommand({ ...addNote, name: 'test.paid-note', spends: true });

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

it('neither repeats nor releases a key that can tell nothing more', async () => {
  const taken = () => problem(409, 'idempotency_recovery_required');
  const unsettled = (outcome: string) =>
    `It is not clear whether ${outcome}, and repeating the request cannot tell. To start again, look whether it happened, then reload the page.`;
  const note = open();
  send.mockRejectedValueOnce(taken());
  await note.run('Hello');
  for (const looks of [1, 2]) {
    expect(find).toHaveBeenCalledTimes(looks);
    expect(note.now).toEqual({
      subject: 'Note',
      state: 'uncertain',
      input: 'Hello',
      message: unsettled('the note was added'),
      check: expect.any(Function),
      clear: expect.any(Function),
    });
    if (looks === 1) await note.check();
  }
  find.mockResolvedValueOnce({ id: 'note-1' });
  await note.check();
  expect(note.now).toMatchObject({ state: 'done', message: 'The note was added.' });

  const mail = open('doc-1', undefined, mailNote);
  send.mockRejectedValueOnce(taken());
  await mail.run('Hello');
  expect(mail.now).toEqual({
    subject: 'Note',
    state: 'uncertain',
    input: 'Hello',
    message: unsettled('the note was mailed'),
    clear: expect.any(Function),
  });
  expect(send).toHaveBeenCalledTimes(2);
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
  const command = defineCommand({
    ...addNote,
    name: 'test.kept-note',
    keep: { read: (target) => kept.get(target), write, settle },
  });
  return { kept, write, settle, command };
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
  const draft = defineCommand({ ...mailNote, key: (text: string) => `draft-${text}` });
  const note = open('doc-1', undefined, draft);
  send.mockRejectedValueOnce(lost());
  await note.run('one');
  await note.repeat();
  expect(keys()).toEqual(['draft-one', 'draft-one']);
});

it('forgets a kept command that only a new page can start again', async () => {
  const { kept, command } = keeping();
  const mail = defineCommand({ ...command, settle: { by: 'repeat' } });
  const note = open('doc-1', undefined, mail);
  send.mockRejectedValueOnce(problem(422, 'idempotency_key_reused'));
  await note.run('Hello');
  expect(note.now).toMatchObject({
    state: 'uncertain',
    message: expect.stringContaining('then reload the page'),
  });
  expect(kept.size).toBe(0);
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
