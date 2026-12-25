import { ApiError } from '@cma/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { IdentityChangedError } from '../transport/identity';
import { composer, messageView, noInput, type SavedInput } from './input';
import { checkMessage, sendMessage, type InputServer } from './inputDelivery';
import { InputStore } from './InputStore';

const full = () => new DOMException('Full', 'QuotaExceededError');
/** A person can read this. The words of the browser can name the record, with the ids in it. */
const notSaved = 'Nothing was sent, because this browser can’t save it.';
const press = {
  id: 'key-1',
  text: 'Hello',
  request: { kind: 'message' },
  from: { signIn: 'sign-in-1', after: 0 },
  box: true,
} as const;

const waiting = {
  id: 'cmd-9',
  text: 'From another tab',
  delivery: { phase: 'accepted', commandId: 'cmd-9' },
} as const;

beforeEach(() => void vi.spyOn(console, 'error').mockImplementation(() => undefined));
afterEach(() => void vi.restoreAllMocks());

function openStore(first: SavedInput = noInput) {
  const written: SavedInput[] = [];
  const write = vi.fn((input: SavedInput) => void written.push(input));
  const restore = vi.fn(() => true);
  const unsaved = vi.fn();
  const store = new InputStore({ read: () => first, write }, () => 'sign-in-1', restore, unsaved);
  const status = () =>
    store.state().messages.map((message) => messageView(store.state(), message, 0).status);
  return {
    store,
    write,
    written,
    restore,
    unsaved,
    status,
    canSend: () => composer(store.state(), 0).canSend,
  };
}

/** Admits the message, and does something right before its answer comes. */
const server = (before: () => void): InputServer => ({
  check: async () => undefined,
  refresh: async () => undefined,
  submit: async () => {
    before();
    return { commandId: 'cmd-1' };
  },
});

it('saves every change before the screen shows it', () => {
  const { store, written } = openStore();
  const seen: unknown[] = [];
  const stop = store.subscribe(() => seen.push(written.at(-1)?.messages));
  store.request({ type: 'pressed', ...press });
  expect(seen).toEqual([store.state().messages]);
  store.report({ type: 'emptied' });
  expect(written).toHaveLength(1);
  stop();
  store.report({ type: 'answered', id: 'key-1', result: { state: 'refused' } });
  expect(written).toHaveLength(2);
  expect(seen).toHaveLength(1);
});

it('sends nothing that the browser cannot save', () => {
  const { store, write } = openStore();
  const submit = vi.fn();
  write.mockImplementation(() => {
    throw full();
  });
  expect(() => sendMessage(store, { ...server(() => undefined), submit }, press)).toThrow(notSaved);
  expect(submit).not.toHaveBeenCalled();
  expect(store.state()).toEqual(noInput);
});

it('takes the answer although the browser cannot save it, and says so', async () => {
  const { store, write, status, canSend, unsaved } = openStore();
  const nothingSaved = () =>
    write.mockImplementation(() => {
      throw full();
    });
  await sendMessage(store, server(nothingSaved), press);
  expect(status()).toEqual(['Sent']);
  expect(canSend()).toBe(true);
  expect(unsaved).toHaveBeenCalledOnce();
});

it('asks about a message by itself although the browser cannot save that it asks', async () => {
  const lost = { ...press, delivery: { phase: 'unconfirmed' } } as const;
  const { store, write, status } = openStore({ ...noInput, messages: [lost] });
  write.mockImplementation(() => {
    throw full();
  });
  const submit = vi.fn();
  const find = vi.fn(async () => 'cmd-1');
  await checkMessage(store, { ...server(() => undefined), submit, find }, 'key-1');
  expect(find).toHaveBeenCalledOnce();
  expect(status()).toEqual(['Sent']);
  // A person who asks can send it once more, so that has to be saved.
  const again = openStore({ ...noInput, messages: [lost] });
  again.write.mockImplementation(() => {
    throw full();
  });
  expect(() => again.store.request({ type: 'asked', id: 'key-1' })).toThrow(notSaved);
  expect(again.status()).toEqual(['Awaiting confirmation']);
  expect(submit).not.toHaveBeenCalled();
});

it('asks right after a request without an answer, also if the browser cannot save that', async () => {
  const { store, write, status } = openStore();
  const submit = async () => {
    write.mockImplementation(() => {
      throw full();
    });
    throw new TypeError('Failed to fetch');
  };
  const find = vi.fn(async () => 'cmd-1');
  await sendMessage(store, { ...server(() => undefined), submit, find }, press);
  expect(find).toHaveBeenCalledOnce();
  expect(status()).toEqual(['Sent']);
});

it('takes the answer although a listener fails, and tells the others', async () => {
  const { store, status, canSend } = openStore();
  let told = 0;
  const failing = () =>
    void store.subscribe(() => {
      throw new Error('A broken screen');
    });
  await sendMessage(
    store,
    server(() => {
      failing();
      store.subscribe(() => void (told += 1));
    }),
    press,
  );
  expect(status()).toEqual(['Sent']);
  expect(canSend()).toBe(true);
  expect(told).toBe(1);
  expect(console.error).toHaveBeenCalledTimes(1);
});

it('changes nothing any more once it is closed', () => {
  const { store, write } = openStore();
  store.request({ type: 'pressed', ...press });
  const before = store.state();
  store.close();
  store.report({ type: 'answered', id: 'key-1', result: { state: 'refused' } });
  expect(store.request({ type: 'pressed', ...press, id: 'key-2' })).toBe(false);
  expect(store.state()).toBe(before);
  expect(write).toHaveBeenCalledTimes(1);
});

describe('when the tab belongs to another account by now', () => {
  const changed = () => {
    throw new IdentityChangedError();
  };

  it('keeps nothing in memory, tells the screen and gives no text back', async () => {
    const { store, write, restore } = openStore();
    const seen: unknown[] = [];
    store.subscribe(() => seen.push(store.state().messages.map(({ text }) => text)));
    const refusing: InputServer = {
      ...server(() => undefined),
      submit: async () => {
        write.mockImplementation(changed);
        throw new ApiError(422, 'Invalid', 'invalid_response_input');
      },
    };
    await sendMessage(store, refusing, press);
    expect(seen).toEqual([['Hello'], []]);
    expect(store.state()).toEqual(noInput);
    expect(restore).not.toHaveBeenCalled();
    // The next press says why nothing happens, and the screen can show it.
    const next = () => store.request({ type: 'pressed', ...press, id: 'key-2' });
    expect(next).toThrow(IdentityChangedError);
  });

  it('takes no press', () => {
    const { store, write } = openStore({ ...noInput, messages: [waiting] });
    write.mockImplementation(changed);
    expect(() => store.request({ type: 'pressed', ...press })).toThrow(IdentityChangedError);
    expect(store.state()).toEqual(noInput);
  });
});
