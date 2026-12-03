import { afterEach, expect, it, vi } from 'vitest';
import { connectionIntentStorageKey, openConnectionIntentStore } from './connections';
import { clearPersistedOnSignOut, retainPersistedOwner } from './persisted';

const scope = '{"type":"launch","id":"fixture-launch"}:false';
const legacyKey = `cma.connection-recovery.v1.${scope}`;
const record = {
  owner: 'fixture-owner',
  needsResume: true,
  pending: {
    intent_id: 'fixture-intent',
    service_id: 'fixture-service',
    force: false,
    started: {
      intent_id: 'fixture-intent',
      service_id: 'fixture-service',
      owner: 'fixture-owner',
      expires_at: '2030-01-01T00:00:00Z',
      hosted_url: 'https://identity.example/connect',
      user_code: 'DEMO',
    },
  },
};

afterEach(() => {
  vi.restoreAllMocks();
  clearPersistedOnSignOut();
  sessionStorage.clear();
});

it('migrates the verified owner intent once and omits the device code from the new snapshot', () => {
  const raw = JSON.stringify(record);
  sessionStorage.setItem(legacyKey, raw);
  const store = openConnectionIntentStore(record.owner, scope);
  const saved = sessionStorage.getItem(connectionIntentStorageKey(record.owner, scope));
  expect(store.getState().record?.pending?.intent_id).toBe('fixture-intent');
  expect(store.isDurable()).toBe(true);
  expect(saved).not.toContain('user_code');
  expect(sessionStorage.getItem(legacyKey)).toBe(raw);
  store.getState().save({ owner: record.owner, needsResume: true });
  store.close();
  const reopened = openConnectionIntentStore(record.owner, scope);
  expect(reopened.getState().record).toEqual({ owner: record.owner, needsResume: true });
});

it('rejects wrong-owner legacy records and clears legacy recovery during sign-out', () => {
  sessionStorage.setItem(legacyKey, JSON.stringify(record));
  const previous = openConnectionIntentStore(record.owner, scope);
  retainPersistedOwner('other-owner');
  expect(previous.getState().record).toBeNull();
  const next = openConnectionIntentStore('other-owner', scope);
  expect(next.getState().record).toEqual({ owner: 'other-owner', needsResume: true });
  clearPersistedOnSignOut();
  expect(next.getState().record).toBeNull();
  expect(sessionStorage.getItem(legacyKey)).toBeNull();
  expect(openConnectionIntentStore(record.owner, scope).getState().record?.pending).toBeUndefined();
});

it('keeps the new intent in memory when storage rejects a write', () => {
  const store = openConnectionIntentStore(record.owner, scope);
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new DOMException('Fixture quota limit', 'QuotaExceededError');
  });
  store.getState().save(record);
  expect(store.isDurable()).toBe(false);
  expect(store.getState().record?.pending?.intent_id).toBe('fixture-intent');
});
