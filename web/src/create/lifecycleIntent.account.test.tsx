import { createClient } from '@cma/client';
import { act, renderHook } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { createRestWebClient } from '../api/rest';
import { createNyxidAuthProvider } from '../auth/nyxid';
import { currentTransportUser } from '../auth/retryMetadata';
import { deferred } from '../data/testing/deferred.test-support';
import { clearPersistedOnOwnerChange } from '../state/persisted';
import { useLifecycleIntent } from './lifecycleIntent';
import { lifecycleFailureMessage } from './lifecycleFailure';
import { emptyTaskDraft, openTaskDraftStore } from './taskDraftStorage';
import { retainTaskViewer } from './taskIdentity';

const owner = 'first-owner';
const other = 'second-owner';
const draft = { ...emptyTaskDraft, text: 'Read the sample document', revision: 'draft-one' };
const body = { name: 'Sample task', initial_message: draft.text };

function session(subject?: string) {
  return Response.json(
    subject === undefined ? { authenticated: false } : { authenticated: true, subject },
  );
}

function fixture() {
  let live: string | undefined = owner;
  const account = vi.fn<typeof fetch>(async () => session(live));
  vi.stubGlobal('fetch', account);
  const sdk = createClient();
  const create = vi.spyOn(sdk.agents, 'createLifecycle').mockResolvedValue({
    id: 'operation-one',
    status: 'provisioning',
  });
  const readAccount = currentTransportUser(createNyxidAuthProvider());
  const client = {
    ...createRestWebClient(sdk, { storage: sessionStorage, currentUser: readAccount }),
    readAgentLifecycle: undefined,
  };
  retainTaskViewer(owner);
  const drafts = openTaskDraftStore(owner);
  drafts.read();
  drafts.save(draft);
  const mount = (viewer = owner) => renderHook(() => useLifecycleIntent(client, viewer));
  return { account, create, readAccount, mount, setLive: (subject?: string) => (live = subject) };
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  sessionStorage.clear();
});

it.each([
  ['no event', undefined],
  ['focus only', new Event('focus')],
  ['wake without a visibility change', new Event('online')],
  ['same-page Back', new PopStateEvent('popstate')],
] as const)('checks the live account before Start after %s', async (_name, event) => {
  const f = fixture();
  const view = f.mount();
  expect(await f.readAccount()).toBe(owner);
  f.setLive(other);
  if (event) window.dispatchEvent(event);
  await act(() => view.result.current.submit(body, draft.revision));
  expect(f.create).not.toHaveBeenCalled();
  expect(f.account).toHaveBeenCalledTimes(2);
  expect(f.account).toHaveBeenLastCalledWith(
    '/auth/session',
    expect.objectContaining({ cache: 'no-store', credentials: 'include' }),
  );
  expect(openTaskDraftStore(owner).read().draft.text).toBe(draft.text);
});

it.each(['a second press', 'reload', 'Back'] as const)(
  'keeps a stopped draft private through %s',
  async (entry) => {
    const f = fixture();
    let view = f.mount();
    f.setLive(other);
    await act(() => view.result.current.submit(body, draft.revision));
    if (entry === 'reload') {
      view.unmount();
      view = f.mount();
    }
    if (entry === 'Back') window.dispatchEvent(new PopStateEvent('popstate'));
    await act(() => view.result.current.submit(body, draft.revision));
    expect(f.create).not.toHaveBeenCalled();
    expect(view.result.current.failure).toEqual({ kind: 'account' });
    expect(openTaskDraftStore(owner).read().draft.text).toBe(draft.text);
  },
);

it('holds a stopped draft through a different viewer and resumes with its owner', async () => {
  const f = fixture();
  let view = f.mount();
  f.setLive(other);
  await act(() => view.result.current.submit(body, draft.revision));
  const originalStart = view.result.current.submit;
  view.unmount();

  clearPersistedOnOwnerChange(true);
  retainTaskViewer(other);
  expect(openTaskDraftStore(other).read().draft.text).toBe('');
  expect(openTaskDraftStore(owner).read().draft.text).toBe(draft.text);
  const otherView = f.mount(other);
  expect(otherView.result.current.intent).toBeUndefined();
  await act(() => originalStart(body, draft.revision));
  await act(() => otherView.result.current.submit());
  expect(f.create).not.toHaveBeenCalled();
  otherView.unmount();

  f.setLive(owner);
  clearPersistedOnOwnerChange(true);
  retainTaskViewer(owner);
  const restored = openTaskDraftStore(owner).read().draft;
  expect(restored.text).toBe(draft.text);
  view = f.mount();
  await act(() => view.result.current.submit(body, restored.revision));
  expect(f.create).toHaveBeenCalledOnce();
});

it('requires a fresh account check before retrying an existing request', async () => {
  const f = fixture();
  f.create.mockRejectedValueOnce(new TypeError('Response lost'));
  const view = f.mount();
  await act(() => view.result.current.submit(body, draft.revision));
  const intent = view.result.current.intent;
  expect(intent).toBeDefined();
  f.setLive(other);
  await act(() => view.result.current.submit());
  expect(f.create).toHaveBeenCalledOnce();
  expect(view.result.current.intent).toEqual(intent);
  expect(openTaskDraftStore(owner).read().draft.text).toBe(draft.text);
});

it('keeps the draft when the live account is unknown', async () => {
  const f = fixture();
  f.setLive();
  const view = f.mount();
  await act(() => view.result.current.submit(body, draft.revision));
  expect(f.create).not.toHaveBeenCalled();
  expect(openTaskDraftStore(owner).read().draft.text).toBe(draft.text);
});

it('stops when the account check times out and ignores a late reply', async () => {
  const f = fixture();
  const timeout = new AbortController();
  const nativeTimeout = AbortSignal.timeout;
  const timer = vi
    .spyOn(AbortSignal, 'timeout')
    .mockImplementation((milliseconds) =>
      milliseconds === 3000 ? timeout.signal : nativeTimeout(milliseconds),
    );
  const held = deferred<Response>();
  f.account.mockReturnValueOnce(held.promise);
  const view = f.mount();
  await act(async () => {
    void view.result.current.submit(body, draft.revision);
  });
  expect(timer).toHaveBeenCalledWith(3000);
  await act(() => timeout.abort(new DOMException('Timeout', 'TimeoutError')));
  expect(view.result.current.pending).toBe(false);
  expect(
    lifecycleFailureMessage(view.result.current.failure, { label: 'Try again', kind: 'recover' }),
  ).toBe('Could not confirm your CMA account. Try again.');
  await act(() => held.resolve(session(owner)));
  expect(f.create).not.toHaveBeenCalled();
  expect(openTaskDraftStore(owner).read().draft.text).toBe(draft.text);
});

it('uses one account read and sends once as soon as that read proves the owner', async () => {
  const f = fixture();
  const live = deferred<Response>();
  f.account.mockReturnValueOnce(live.promise);
  const view = f.mount();
  const start = view.result.current.submit;
  await act(async () => {
    void start(body, draft.revision);
    await start(body, draft.revision);
    expect(f.create).not.toHaveBeenCalled();
  });
  expect(f.account).toHaveBeenCalledOnce();
  await act(() => live.resolve(session(owner)));
  expect(f.create).toHaveBeenCalledOnce();
});

it('discards an owner answer superseded by another live account read', async () => {
  const f = fixture();
  const held = deferred<Response>();
  f.account.mockReturnValueOnce(held.promise);
  const view = f.mount();
  await act(async () => {
    void view.result.current.submit(body, draft.revision);
  });
  expect(f.account).toHaveBeenCalledOnce();
  f.setLive(other);
  expect(await f.readAccount()).toBe(other);
  await act(() => held.resolve(session(owner)));
  expect(f.create).not.toHaveBeenCalled();
  expect(openTaskDraftStore(owner).read().draft.text).toBe(draft.text);
});

it.each(['Start read first', 'background read first'])(
  'starts once when overlapping reads return the same account, %s',
  async (order) => {
    const f = fixture();
    const startRead = deferred<Response>();
    const backgroundRead = deferred<Response>();
    f.account.mockReturnValueOnce(startRead.promise).mockReturnValueOnce(backgroundRead.promise);
    const view = f.mount();
    await act(async () => {
      void view.result.current.submit(body, draft.revision);
    });
    const background = f.readAccount();

    const [first, last] =
      order === 'Start read first' ? [startRead, backgroundRead] : [backgroundRead, startRead];
    await act(() => first.resolve(session(owner)));
    expect(f.create).not.toHaveBeenCalled();
    expect(view.result.current.pending).toBe(true);
    await act(() => last.resolve(session(owner)));
    await expect(background).resolves.toBe(owner);
    expect(f.create).toHaveBeenCalledOnce();
    expect(f.account).toHaveBeenCalledTimes(2);
  },
);

it.each([
  ['same account throughout', owner, true],
  ['changes to another account and back', other, false],
  ['signs out and back in', undefined, false],
] as const)('checks three overlapping reads when the account %s', async (_name, middle, send) => {
  const f = fixture();
  const startRead = deferred<Response>();
  const middleRead = deferred<Response>();
  const lastRead = deferred<Response>();
  f.account
    .mockReturnValueOnce(startRead.promise)
    .mockReturnValueOnce(middleRead.promise)
    .mockReturnValueOnce(lastRead.promise);
  const view = f.mount();
  await act(async () => {
    void view.result.current.submit(body, draft.revision);
  });
  const background = [f.readAccount(), f.readAccount()];

  await act(() => lastRead.resolve(session(owner)));
  await act(() => startRead.resolve(session(owner)));
  expect(f.create).not.toHaveBeenCalled();
  expect(view.result.current.pending).toBe(true);
  await act(() => middleRead.resolve(session(middle)));

  await Promise.all(background);
  expect(f.create).toHaveBeenCalledTimes(send ? 1 : 0);
  expect(f.account).toHaveBeenCalledTimes(3);
  if (!send) expect(view.result.current.failure).toEqual({ kind: 'account' });
});

it('keeps the draft and reports unavailable confirmation when the newest read fails', async () => {
  const f = fixture();
  const startRead = deferred<Response>();
  const backgroundRead = deferred<Response>();
  f.account.mockReturnValueOnce(startRead.promise).mockReturnValueOnce(backgroundRead.promise);
  const view = f.mount();
  await act(async () => {
    void view.result.current.submit(body, draft.revision);
  });
  const background = f.readAccount().catch((error: unknown) => error);
  await act(() => startRead.resolve(session(owner)));
  await act(() => backgroundRead.reject(new TypeError('Network unavailable')));
  await background;
  expect(f.create).not.toHaveBeenCalled();
  expect(
    lifecycleFailureMessage(view.result.current.failure, { label: 'Try again', kind: 'recover' }),
  ).toBe('Could not confirm your CMA account. Try again.');
  expect(openTaskDraftStore(owner).read().draft.text).toBe(draft.text);
});

it('uses the newer account when it finishes after the Start read', async () => {
  const f = fixture();
  const startRead = deferred<Response>();
  const backgroundRead = deferred<Response>();
  f.account.mockReturnValueOnce(startRead.promise).mockReturnValueOnce(backgroundRead.promise);
  const view = f.mount();
  await act(async () => {
    void view.result.current.submit(body, draft.revision);
  });
  const background = f.readAccount();
  await act(() => startRead.resolve(session(owner)));
  expect(view.result.current.pending).toBe(true);
  await act(() => backgroundRead.resolve(session(other)));
  await expect(background).resolves.toBe(other);
  expect(f.create).not.toHaveBeenCalled();
  expect(view.result.current.failure).toEqual({ kind: 'account' });
});

it('keeps the draft and reports unavailable confirmation when overlapping reads exceed the limit', async () => {
  const f = fixture();
  const startRead = deferred<Response>();
  f.account.mockReturnValueOnce(startRead.promise);
  const view = f.mount();
  await act(async () => {
    void view.result.current.submit(body, draft.revision);
  });
  await Promise.all(Array.from({ length: 8 }, () => f.readAccount()));
  await act(() => startRead.resolve(session(owner)));
  expect(f.create).not.toHaveBeenCalled();
  expect(f.account).toHaveBeenCalledTimes(9);
  expect(view.result.current.failure).toEqual({ kind: 'account-unconfirmed' });
  expect(openTaskDraftStore(owner).read().draft.text).toBe(draft.text);
});

it('aborts Start while it is waiting for a newer account read', async () => {
  const f = fixture();
  const startRead = deferred<Response>();
  const backgroundRead = deferred<Response>();
  f.account.mockReturnValueOnce(startRead.promise).mockReturnValueOnce(backgroundRead.promise);
  const view = f.mount();
  await act(async () => {
    void view.result.current.submit(body, draft.revision);
  });
  const background = f.readAccount();
  await act(() => startRead.resolve(session(owner)));
  expect(view.result.current.pending).toBe(true);
  act(() => expect(view.result.current.clear()).toBe(true));
  await act(() => backgroundRead.resolve(session(owner)));
  await expect(background).resolves.toBe(owner);
  expect(f.create).not.toHaveBeenCalled();
});

it('starts a new account read for Start while an older read is still pending', async () => {
  const f = fixture();
  const held = deferred<Response>();
  f.account.mockReturnValueOnce(held.promise);
  const priorRead = f.readAccount();
  const view = f.mount();
  f.setLive(other);
  await act(() => view.result.current.submit(body, draft.revision));
  expect(f.account).toHaveBeenCalledTimes(2);
  expect(f.create).not.toHaveBeenCalled();
  held.resolve(session(owner));
  await priorRead;
  expect(f.create).not.toHaveBeenCalled();
});

it('discards a late account result when the intent was cleared during the check', async () => {
  const f = fixture();
  const held = deferred<Response>();
  f.account.mockReturnValueOnce(held.promise);
  const view = f.mount();
  await act(async () => {
    void view.result.current.submit(body, draft.revision);
  });
  act(() => expect(view.result.current.clear()).toBe(true));
  await act(() => held.resolve(session(owner)));
  expect(f.create).not.toHaveBeenCalled();
  expect(openTaskDraftStore(owner).read().draft.text).toBe(draft.text);
});
