import { QueryClientProvider } from '@tanstack/react-query';
import { ApiError } from '@cma/client';
import { act, fireEvent, render, screen } from '@testing-library/react';
import { useLayoutEffect, useState } from 'react';
import { beforeEach, expect, it, vi } from 'vitest';
import { unavailableClient } from '../../api/client';
import { CmaReadScope } from '../../api/context';
import { AuthContextProvider, useAuth } from '../../auth/context';
import { clearSignedOutTab } from '../../auth/tabRecovery';
import type { AuthState } from '../../auth/types';
import { PUBLIC_USER } from '../../test/public';
import { Button } from '../../ui/Button';
import { CommandFeedback } from '../../ui/CommandFeedback';
import { QueryIdentityProvider } from '../QueryIdentityProvider';
import { createQueryClient } from '../queryClient';
import { deferred } from '../testing/deferred.test-support';
import { defineCommand, type Attempt, type Kept } from './spec';
import { useCommand } from './useCommand';

interface Note {
  readonly id: string;
}
const NOTE = { id: 'note-1' };
const send = vi.fn<(text: string, attempt: Attempt) => Promise<Note>>();
const find = vi.fn<() => Promise<Note | undefined>>();
const onDone = vi.fn();
const current = vi.fn<() => Promise<AuthState>>();
/** What the browser keeps, for each account. */
const kept = new Map<string, Kept<string> | 'unreadable'>();

function noteOf(by: 'lookup' | 'repeat') {
  return defineCommand({
    name: 'test.add-note',
    subject: 'Note',
    outcome: 'the note was added',
    shownIn: 'the notes of this document',
    send: (_client, _target, text: string, attempt) => send(text, attempt),
    keyLasts: 'forever',
    settle:
      by === 'repeat'
        ? { by }
        : {
            by,
            find: async () => {
              const value = await find();
              return value && { value };
            },
          },
    codes: { final: [] },
    refusals: {},
    keep: {
      read: ({ account }) => {
        const record = kept.get(account);
        if (record === 'unreadable') throw new SyntaxError('Unreadable');
        return record;
      },
      write: ({ account }, sent) => void kept.set(account, sent),
      settle: ({ account }) => void kept.delete(account),
      forget: ({ account }) => void kept.delete(account),
    },
  });
}
const commands = { lookup: noteOf('lookup'), repeat: noteOf('repeat') };

let latest: ReturnType<typeof useCommand<string, Note>>;
function Notes({ by }: { readonly by: 'lookup' | 'repeat' }) {
  const note = useCommand(commands[by], 'doc-1', { onDone });
  useLayoutEffect(() => {
    latest = note;
  });
  return (
    <>
      <Button held={!note.run} onClick={() => note.run?.('Hello')}>
        Add
      </Button>
      <span data-testid="state">{note.state}</span>
      <CommandFeedback command={note} />
    </>
  );
}

interface Shown {
  readonly by?: 'lookup' | 'repeat';
  readonly open?: boolean;
  /** Counts how often the rights of the account have changed. */
  readonly rights?: number;
}
/** Counts the accounts in the same way as `App`. */
function Account({ by = 'lookup', open = true, rights = 0 }: Shown) {
  const { state } = useAuth();
  const known = state.status === 'authenticated' ? state.user.id : undefined;
  const id = state.status === 'anonymous' ? 'anonymous' : known;
  const [scope, setScope] = useState({ id, epoch: 0 });
  if (id !== undefined && scope.id !== id) setScope({ id, epoch: scope.epoch + 1 });
  return (
    <QueryIdentityProvider epoch={scope.epoch + rights}>
      {open ? <Notes by={by} /> : null}
    </QueryIdentityProvider>
  );
}

const provider = { current, signIn: vi.fn(), signOut: vi.fn() };
async function signedIn(shown: Shown = {}) {
  const cache = createQueryClient();
  const page = (props: Shown) => (
    <QueryClientProvider client={cache}>
      <CmaReadScope client={unavailableClient}>
        <AuthContextProvider provider={provider}>
          <Account {...props} />
        </AuthContextProvider>
      </CmaReadScope>
    </QueryClientProvider>
  );
  const { rerender } = render(page(shown));
  await act(async () => undefined);
  return { show: (props: Shown) => rerender(page(props)) };
}

const user = (id: string): AuthState => ({
  status: 'authenticated',
  user: { ...PUBLIC_USER, id },
});
/** Somebody returns to the page, so it reads the account again. The result confirms it. */
async function checkAccount() {
  const answer = deferred<AuthState>();
  current.mockReturnValueOnce(answer.promise);
  await act(async () => fireEvent.focus(window));
  return async (account: AuthState) => {
    await act(async () => answer.resolve(account));
    // The caches of an account that left are cleared before the new one is ready.
    await act(() => new Promise<void>((resolve) => setTimeout(resolve)));
  };
}
const changeTo = async (id: string) => (await checkAccount())(user(id));
const button = (name: string) => screen.getByRole('button', { name });
const press = (name: string) => act(async () => fireEvent.click(button(name)));
const state = () => screen.getByTestId('state').textContent;

beforeEach(() => {
  clearSignedOutTab();
  kept.clear();
  onDone.mockReset();
  current.mockReset().mockResolvedValue(user('first'));
  send.mockReset().mockResolvedValue(NOTE);
  find.mockReset().mockResolvedValue(undefined);
});

it('drops a press while the account is checked, and sends the next one once', async () => {
  await signedIn();
  act(() => button('Add').focus());
  const before = latest;
  const confirm = await checkAccount();
  expect(button('Add')).toHaveAttribute('aria-disabled', 'true');
  expect(button('Add')).toHaveFocus();
  await press('Add');
  // The check can also begin between the last render and the press.
  await act(async () => before.run?.('Hello'));
  await confirm(user('first'));
  expect(button('Add')).not.toHaveAttribute('aria-disabled');
  expect(button('Add')).toHaveFocus();
  expect(state()).toBe('idle');
  expect(send).not.toHaveBeenCalled();
  expect(kept.size).toBe(0);

  await press('Add');
  expect(send).toHaveBeenCalledOnce();
  expect(state()).toBe('done');
});

it('sends nothing while nobody is signed in', async () => {
  await signedIn();
  const signOut = await checkAccount();
  await signOut({ status: 'anonymous' });
  expect(button('Add')).toHaveAttribute('aria-disabled', 'true');
  await press('Add');
  await act(async () => latest.run?.('Hello'));
  expect(send).not.toHaveBeenCalled();
  expect(kept.size).toBe(0);
});

it.each([
  ['Check status', 'lookup', 1, 0],
  ['Try again', 'repeat', 0, 1],
  ['Start again', 'lookup', 0, 0],
] as const)('holds "%s" while the account is checked', async (label, by, looks, sends) => {
  const record = { input: 'Hello', key: 'sent-before', sentAt: Date.now() };
  kept.set('first', label === 'Start again' ? 'unreadable' : record);
  await signedIn({ by });
  const name = `${label}: Note`;
  act(() => button(name).focus());
  const before = latest;
  const confirm = await checkAccount();
  await press(name);
  await act(async () => {
    if (before.state === 'uncertain') await (before.check ?? before.repeat ?? before.restart)?.();
  });
  expect(button(name)).toHaveAttribute('aria-disabled', 'true');
  expect(button(name)).toHaveFocus();
  await confirm(user('first'));
  expect(state()).toBe('uncertain');
  expect(find).not.toHaveBeenCalled();
  expect(send).not.toHaveBeenCalled();
  expect(kept.size).toBe(1);

  await press(name);
  expect(find).toHaveBeenCalledTimes(looks);
  expect(send).toHaveBeenCalledTimes(sends);
  if (label !== 'Check status') expect(kept.size).toBe(0);
});

it('shows an answer from the time of the check after the same account is confirmed', async () => {
  const answer = deferred<Note>();
  send.mockReturnValueOnce(answer.promise);
  await signedIn();
  await press('Add');
  const confirm = await checkAccount();
  await act(async () => answer.resolve(NOTE));
  expect(state()).toBe('sending');
  expect(onDone).not.toHaveBeenCalled();
  await confirm(user('first'));
  expect(state()).toBe('done');
  expect(onDone).toHaveBeenCalledExactlyOnceWith(NOTE, 'Hello', false);
  expect(kept.size).toBe(0);
  expect(send).toHaveBeenCalledOnce();
});

it('shows another account neither the answer nor the open question', async () => {
  const answer = deferred<Note>();
  send.mockReturnValueOnce(answer.promise);
  await signedIn();
  await press('Add');
  const confirm = await checkAccount();
  await act(async () => answer.resolve(NOTE));
  await confirm(user('second'));
  expect(state()).toBe('idle');
  expect(screen.getAllByRole('button')).toEqual([button('Add')]);
  expect(onDone).not.toHaveBeenCalled();
  // The record stays with the account that sent the request, so it can still find the result.
  expect([...kept.keys()]).toEqual(['first']);

  await changeTo('first');
  expect(state()).toBe('uncertain');
  expect(screen.getByRole('alert')).toHaveTextContent(
    'Your access changed before the answer could be shown, so it is not clear whether the note was added.',
  );
  find.mockResolvedValueOnce(NOTE);
  await press('Check status: Note');
  expect(onDone).toHaveBeenCalledExactlyOnceWith(NOTE, 'Hello', true);
  expect(kept.size).toBe(0);
  expect(send).toHaveBeenCalledOnce();
});

it('stops the request of a person who signs in with another account', async () => {
  send.mockImplementationOnce(
    (_text, { signal }) =>
      new Promise((_resolve, reject) => {
        signal.addEventListener('abort', () => reject(signal.reason as Error));
      }),
  );
  const page = await signedIn();
  await press('Add');
  expect(state()).toBe('sending');
  await changeTo('second');
  expect(state()).toBe('idle');
  expect(send.mock.calls[0]![1].signal.aborted).toBe(true);

  // The second account is refused after its page closed, and leaves before anything shows that.
  const answer = deferred<Note>();
  send.mockReturnValueOnce(answer.promise);
  await press('Add');
  page.show({ open: false });
  await act(async () => answer.reject(new ApiError(422, 'Server detail', 'note_too_long')));
  await changeTo('first');
  page.show({ open: true });
  expect(state()).toBe('uncertain');
  expect(button('Check status: Note')).not.toHaveAttribute('aria-disabled');
  await changeTo('second');
  expect(state()).toBe('idle');
  expect(send).toHaveBeenCalledTimes(2);
});

it('leaves a refusal on the screen when the rights of the account change', async () => {
  const answer = deferred<Note>();
  send.mockReturnValueOnce(answer.promise);
  const page = await signedIn();
  await press('Add');
  page.show({ open: false });
  await act(async () => answer.reject(new ApiError(422, 'Server detail', 'note_too_long')));
  page.show({ open: true });
  expect(state()).toBe('refused');

  page.show({ open: true, rights: 1 });
  await act(() => new Promise<void>((resolve) => setTimeout(resolve)));
  expect(button('Add')).not.toHaveAttribute('aria-disabled');
  expect(state()).toBe('refused');
  expect(screen.getByRole('alert')).toBeVisible();
});

it('keeps a success that nobody has seen for the account that asked', async () => {
  const answer = deferred<Note>();
  send.mockReturnValueOnce(answer.promise);
  const page = await signedIn();
  await press('Add');
  page.show({ open: false });
  await act(async () => answer.resolve(NOTE));
  await changeTo('second');
  page.show({ open: true });
  expect(state()).toBe('idle');
  expect(screen.queryByText('The note was added.')).not.toBeInTheDocument();

  await changeTo('first');
  expect(state()).toBe('done');
  expect(screen.getByText('The note was added.')).toBeVisible();
  expect(onDone).not.toHaveBeenCalled();
  expect(send).toHaveBeenCalledOnce();
});
