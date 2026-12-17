import { afterEach, describe, expect, it, vi } from 'vitest';
import { agentDraftKey } from '../agent/draftStorage';
import { legacyTaskDraftStorageKey, taskDraftStorageKey } from '../create/taskDraftStorage';
import { preparationDraftKey } from '../preparation/preparationDraftStorage';
import { newChannelDraftKey } from '../services/channelForm/newChannelDraft';
import { createDraftsStore } from './drafts';
import { clearPersistedOnSignOut, persisted, retainPersistedOwner } from './persisted';

const key = 'cma:drafts:user:owner-a';

function seedAgent(owner: string, text = 'Unsent agent message') {
  const agentId = 'agent-one';
  const key = agentDraftKey(owner, agentId);
  const raw = JSON.stringify({
    version: 1,
    owner,
    agentId,
    revision: 'original-revision',
    text,
    attachments: [],
    commandKey: 'original-command',
  });
  sessionStorage.setItem(key, raw);
  return { key, raw };
}

afterEach(() => {
  vi.restoreAllMocks();
  clearPersistedOnSignOut();
  sessionStorage.clear();
});

describe('first-open draft migration', () => {
  it('imports owned drafts across the current formats and leaves predecessor entries in place', () => {
    const owner = 'owner-a';
    const agent = seedAgent(owner);
    const foreign = seedAgent('owner-b', 'Other account');
    const preparationScope = { owner, sandboxId: 'sandbox-one', intentKey: 'intent-one' };
    const preparation = preparationDraftKey(preparationScope);
    const legacyTask = legacyTaskDraftStorageKey(owner, 'workspace-one');
    const currentTask = taskDraftStorageKey(owner, 'workspace-one');
    const legacyRaw = JSON.stringify({ version: 2, text: 'Legacy task' });
    sessionStorage.setItem(
      preparation,
      JSON.stringify({ version: 1, scope: preparationScope, revision: 'prep-one', text: 'Prep' }),
    );
    sessionStorage.setItem(legacyTask, legacyRaw);
    sessionStorage.setItem(
      currentTask,
      JSON.stringify({
        version: 3,
        text: 'Current task',
        legacyObserved: legacyRaw,
        recoverable: [{ id: 'recovered-one', draft: { text: 'Recoverable task' } }],
      }),
    );
    sessionStorage.setItem(
      newChannelDraftKey,
      JSON.stringify({
        owner,
        fields: {
          name: 'Channel',
          sources: [],
          profile: {
            environment: { sample: 'Omit this private field' },
            context: { mcp_servers: [{ name: 'Omit this server' }] },
          },
        },
        open: true,
      }),
    );
    const store = createDraftsStore(owner);
    const { byScope } = store.getState();
    expect(Object.keys(byScope).sort()).toEqual(
      [agent.key, preparation, legacyTask, currentTask, newChannelDraftKey].sort(),
    );
    expect(JSON.parse(byScope[agent.key] ?? '{}')).toEqual(JSON.parse(agent.raw));
    expect(byScope[preparation]).toContain('Prep');
    expect(byScope[legacyTask]).toContain('Legacy task');
    expect(byScope[currentTask]).toContain('Recoverable task');
    expect(byScope[newChannelDraftKey]).toContain('Channel');
    expect(byScope[newChannelDraftKey]).not.toContain('Omit this');
    expect(byScope[foreign.key]).toBeUndefined();
    expect(sessionStorage.getItem(agent.key)).toBe(agent.raw);
    expect(sessionStorage.getItem(legacyTask)).toBe(legacyRaw);
    expect(store.isDurable()).toBe(true);
  });

  it('does not resurrect a cleared draft or import later predecessor writes on reload', () => {
    const first = seedAgent('owner-a');
    const store = createDraftsStore('owner-a');
    store.getState().clear(first.key);
    store.getState().save('form', 'New edit');
    store.close();
    seedAgent('owner-a', 'Later predecessor edit');
    expect(createDraftsStore('owner-a').getState().byScope).toEqual({ form: 'New edit' });
  });

  it('preserves a malformed predecessor and imports the other valid scopes', () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    const malformed = agentDraftKey('owner-a', 'broken');
    const foreignOrigin = agentDraftKey('owner-a', 'other-origin').replace(
      location.origin,
      'https://other.example',
    );
    sessionStorage.setItem(malformed, 'invalid JSON');
    sessionStorage.setItem(foreignOrigin, '{}');
    const valid = seedAgent('owner-a');
    const store = createDraftsStore('owner-a');
    const { byScope } = store.getState();
    expect(Object.keys(byScope)).toEqual([valid.key]);
    expect(JSON.parse(byScope[valid.key] ?? '{}')).toEqual(JSON.parse(valid.raw));
    expect(sessionStorage.getItem(malformed)).toBe('invalid JSON');
    expect(warn).toHaveBeenCalledOnce();
  });
});

describe('persisted drafts lifecycle', () => {
  it('isolates owners and rejects a stale write after account change and sign-out', () => {
    const a = createDraftsStore('owner-a');
    const saveFromA = a.getState().save;
    saveFromA('shared-scope', 'Owned by A');
    retainPersistedOwner('owner-b');
    expect(a.getState().byScope).toEqual({});
    saveFromA('shared-scope', 'Stale edit');
    const b = createDraftsStore('owner-b');
    expect(b.getState().byScope).toEqual({});
    b.getState().save('shared-scope', 'Owned by B');
    expect(sessionStorage.getItem(key)).toContain('Owned by A');
    sessionStorage.setItem('unrelated-state', 'keep');
    clearPersistedOnSignOut();
    expect(b.getState().byScope).toEqual({});
    expect(sessionStorage.getItem(key)).toBeNull();
    expect(sessionStorage.getItem('cma:drafts:user:owner-b')).toBeNull();
    expect(sessionStorage.getItem('unrelated-state')).toBe('keep');
  });

  it('keeps edits in memory during a write refusal and persists the next update', () => {
    const store = createDraftsStore('owner-a');
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    const write = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new DOMException('Storage refused a write', 'QuotaExceededError');
    });
    store.getState().save('form', 'Retained edit');
    expect(store.isDurable()).toBe(false);
    expect(store.getState().byScope.form).toBe('Retained edit');
    expect(sessionStorage.getItem(key)).not.toContain('Retained edit');
    expect(warn).toHaveBeenCalledOnce();
    write.mockRestore();
    store.getState().save('another-form', 'Second edit');
    expect(store.isDurable()).toBe(true);
    expect(sessionStorage.getItem(key)).toContain('Retained edit');
  });

  it('keeps the saved edit when a second handle writes from an older snapshot', () => {
    vi.spyOn(console, 'warn').mockImplementation(() => {});
    const first = createDraftsStore('owner-a');
    const second = createDraftsStore('owner-a');
    first.getState().save('first', 'Saved edit');
    second.getState().save('second', 'Stale edit');
    expect(second.isDurable()).toBe(false);
    expect(second.getState().byScope.second).toBe('Stale edit');
    expect(createDraftsStore('owner-a').getState().byScope).toEqual({ first: 'Saved edit' });
  });

  it.each([
    'invalid JSON',
    JSON.stringify({ owner: 'owner-b', version: 1, state: { byScope: { form: 'Other owner' } } }),
    JSON.stringify({ owner: 'owner-a', version: 2, state: { byScope: { form: 'Newer version' } } }),
    JSON.stringify({ owner: 'owner-a', version: 1, state: { byScope: { form: 42 } } }),
  ])('preserves an unreadable envelope while accepting new in-memory edits', (raw) => {
    vi.spyOn(console, 'warn').mockImplementation(() => {});
    sessionStorage.setItem(key, raw);
    const store = createDraftsStore('owner-a');
    expect(store.getState().byScope).toEqual({});
    store.getState().save('form', 'In memory');
    expect(store.getState().byScope.form).toBe('In memory');
    expect(store.isDurable()).toBe(false);
    expect(sessionStorage.getItem(key)).toBe(raw);
  });

  it('quarantines records after refused sign-out deletion, then retries cleanup before opening', () => {
    const store = createDraftsStore('owner-a');
    store.getState().save('form', 'Before sign-out');
    vi.spyOn(console, 'warn').mockImplementation(() => {});
    const remove = vi.spyOn(Storage.prototype, 'removeItem').mockImplementation(() => {
      throw new DOMException('Storage refused deletion', 'SecurityError');
    });
    clearPersistedOnSignOut();
    expect(store.getState().byScope).toEqual({});
    expect(createDraftsStore('owner-a').getState().byScope).toEqual({});
    remove.mockRestore();
    expect(createDraftsStore('owner-a').getState().byScope).toEqual({});
    expect(sessionStorage.getItem(key)).not.toContain('Before sign-out');
  });
});

it('passes an existing version to the migrator and commits the new version', () => {
  const name = 'cma:prototype:user:owner-a';
  sessionStorage.setItem(name, JSON.stringify({ owner: 'owner-a', version: 0, state: 'previous' }));
  const migrate = vi.fn((value: unknown) => ({ text: String(value) }));
  const store = persisted(() => ({ text: '' }), {
    name: 'prototype',
    owner: 'owner-a',
    version: 1,
    partialize: (state) => state,
    decode: (state) => {
      if (
        state === null ||
        typeof state !== 'object' ||
        !('text' in state) ||
        typeof state.text !== 'string'
      )
        throw new Error('Invalid prototype state.');
      return { text: state.text };
    },
    migrate,
  });
  expect(migrate).toHaveBeenCalledWith('previous', 0, sessionStorage);
  expect(store.getState().text).toBe('previous');
  expect(JSON.parse(sessionStorage.getItem(name) ?? '')).toMatchObject({ version: 1 });
});
