import { afterEach, expect, it, vi } from 'vitest';
import { createDraftsStore } from '../drafts';
import { clearPersistedOnSignOut, retainPersistedOwner } from '../persisted';

const key = 'cma:drafts:user:owner-a';
const scope = 'form:example';

afterEach(() => {
  clearPersistedOnSignOut();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

it('keeps the last bounded draft if a new payload has an invalid type or exceeds its budget', () => {
  const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
  const store = createDraftsStore('owner-a');
  const save = store.getState().save;
  const prior = JSON.stringify({ name: 'Unsent' });
  expect(save(scope, prior)).toBe(true);
  expect(save(scope, '[]')).toBe(false);
  expect(save(scope, 'not JSON')).toBe(false);
  expect(save('form:', '{}')).toBe(false);
  expect(save('__proto__', '{}')).toBe(false);
  expect(save(scope, JSON.stringify({ name: 'é'.repeat(540_000) }))).toBe(false);
  expect(store.getState().byScope[scope]).toBe(prior);
  expect(createDraftsStore('owner-a').getState().byScope[scope]).toBe(prior);
  expect(warn).toHaveBeenCalledTimes(5);
});

it('preserves incompatible stored data and rejects its form payload on reopen', () => {
  vi.spyOn(console, 'warn').mockImplementation(() => {});
  const raw = JSON.stringify({
    owner: 'owner-a',
    version: 1,
    state: { byScope: { [scope]: 'null' } },
  });
  sessionStorage.setItem(key, raw);
  const store = createDraftsStore('owner-a');
  expect(store.getState().byScope).toEqual({});
  expect(store.isDurable()).toBe(false);
  expect(sessionStorage.getItem(key)).toBe(raw);
});

it('revokes a queued save when the authenticated owner changes', () => {
  vi.useFakeTimers();
  const store = createDraftsStore('owner-a');
  const oldSave = store.getState().save;
  const queued = vi.fn(() => oldSave(scope, JSON.stringify({ name: 'Previous owner' })));
  setTimeout(queued, 300);
  retainPersistedOwner('owner-b');
  const next = createDraftsStore('owner-b');
  vi.advanceTimersByTime(300);
  expect(queued).toHaveReturnedWith(false);
  expect(store.getState().byScope).toEqual({});
  expect(next.getState().byScope).toEqual({});
  expect(sessionStorage.getItem(key)).not.toContain('Previous owner');
});
