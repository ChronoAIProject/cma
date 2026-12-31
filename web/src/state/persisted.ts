import { persist, type PersistStorage } from 'zustand/middleware';
import { createStore } from 'zustand/vanilla';

function tabStorageBackend(): Storage {
  return window.sessionStorage;
}

/** Read lazily so callers can handle a browser that denies tab storage access. */
export function tabStorage(): Storage {
  const storage = tabStorageBackend();
  const pending = storage.getItem(cleanupMarker);
  if (pending === 'sign-out' || pending === 'owner-change' || pending === 'refresh-owner-change') {
    cleanupPending = strongestCleanup(pending);
  }
  if (cleanupPending) clearSessionRecords(cleanupPending);
  if (cleanupPending) throw new Error('Persisted tab cleanup is pending.');
  return storage;
}

/** Browser-wide preferences and sign-out notices keep their local lifetime. */
export function browserStorage(): Storage {
  return window.localStorage;
}

// Persist only calls migrate when it sees a record with a different version.
export const firstOpen = -1;
const applicationKey = /^cma[:.-]/;
export const agentShareHandoffPrefix = 'cma:agent-share:';
export const documentShareHandoffPrefix = 'cma:document-share:';
export const botSetupHandoffKey = 'cma:bot-father-draft:v2';
export const legacyBotSetupHandoffKey = 'cma:bot-father-draft:v1';
export const draftCredentialRecoveryPrefix = 'cma:draft-credential-recovery:';
export const triggerCreateRecoveryPrefix = 'cma:trigger-create:user:';
export const documentCreationRecoveryPrefix = 'cma:document-creation:';
export const sandboxCreationRecoveryPrefix = 'cma:sandbox-creation:user:';
export const recoveryOwnerNoticeKey = 'cma:recovery-owner-notice';
const openStores = new Map<() => void, string>();
type Cleanup = 'sign-out' | 'owner-change' | 'refresh-owner-change';
const cleanupPriority: Record<Cleanup, number> = {
  'refresh-owner-change': 0,
  'owner-change': 1,
  'sign-out': 2,
};
let cleanupPending: Cleanup | undefined;
let recoveryGeneration = 0;
const cleanupMarker = 'cma.auth.tab-cleanup';
const taskCreateHoldPrefix = 'cma:task-create-hold:';
const authKeys = new Set([
  'cma.auth.silent-attempt',
  'cma.auth.confirmed-sign-out',
  'cma.auth.sign-in-started',
  cleanupMarker,
]);

export function holdTaskCreateRecord(key: string) {
  const storage = tabStorageBackend();
  if (storage.getItem(key) !== null) storage.setItem(taskCreateHoldPrefix + key, '1');
}

export function releaseTaskCreateRecord(key: string) {
  try {
    tabStorageBackend().removeItem(taskCreateHoldPrefix + key);
  } catch {
    // A failed cleanup does not change the outcome of the create.
  }
}

export function isHeldTaskCreateRecord(key: string, storage = tabStorageBackend()) {
  return storage.getItem(taskCreateHoldPrefix + key) === '1';
}

export function tabRecoveryGeneration() {
  return recoveryGeneration;
}

function strongestCleanup(reason: Cleanup): Cleanup {
  return cleanupPending && cleanupPriority[cleanupPending] > cleanupPriority[reason]
    ? cleanupPending
    : reason;
}

type Update<State> = Partial<State> | ((state: State) => Partial<State>);

interface Persistence<State, Snapshot extends Partial<State>> {
  readonly name: string;
  readonly owner: string;
  readonly version: number;
  readonly partialize: (state: State) => Snapshot;
  readonly decode: (stored: unknown) => Snapshot;
  readonly migrate: (stored: unknown, version: number, storage: Storage) => Snapshot;
}

function isVerifiedHandoffKey(key: string) {
  return (
    key.startsWith(documentShareHandoffPrefix) ||
    key.startsWith(agentShareHandoffPrefix) ||
    key === botSetupHandoffKey ||
    key === legacyBotSetupHandoffKey
  );
}

export function removeVerifiedHandoffRecord(storage: Storage, key: string) {
  try {
    storage.removeItem(key);
  } catch {
    // An empty record also invalidates the handoff after reload.
    storage.setItem(key, '');
    console.warn('A retained handoff was invalidated after storage refused deletion.');
  }
}

function clearSessionRecords(reason: Cleanup) {
  try {
    const storage = tabStorageBackend();
    // Preserve the cleanup requirement across a reload if record removal fails.
    try {
      storage.setItem(cleanupMarker, reason);
    } catch {
      console.warn('Could not retain the tab cleanup marker.');
    }
    const keys = Array.from({ length: storage.length }, (_, index) => storage.key(index));
    let failed = false;
    for (const key of keys) {
      if (key === null || !applicationKey.test(key) || authKeys.has(key)) continue;
      // These handoffs have their own verified claim/invalidation lifecycle.
      const handoff = isVerifiedHandoffKey(key);
      if (reason !== 'sign-out' && handoff) continue;
      if (
        reason !== 'sign-out' &&
        (isHeldTaskCreateRecord(key, storage) ||
          (key.startsWith(taskCreateHoldPrefix) &&
            storage.getItem(key.slice(taskCreateHoldPrefix.length)) !== null))
      )
        continue;
      // Submitted public requests are already owner-bound and can have an
      // uncertain outcome. Their existing recovery contract prevents another
      // account from submitting a replacement before the original settles.
      if (reason !== 'sign-out' && key === 'cma:public-intent') continue;
      // A Start receipt is already bound to its original account and must
      // survive a refresh that temporarily verifies a different account.
      // Review recovery checks that account before replaying the command.
      // Retain the notice along with the receipt so a cleanup retry after a
      // document replacement can still detect a subsequent sign-out.
      if (
        reason === 'refresh-owner-change' &&
        (key.startsWith(draftCredentialRecoveryPrefix) ||
          key.startsWith(triggerCreateRecoveryPrefix) ||
          key.startsWith(documentCreationRecoveryPrefix) ||
          key.startsWith(sandboxCreationRecoveryPrefix) ||
          key === recoveryOwnerNoticeKey)
      )
        continue;
      try {
        if (handoff) removeVerifiedHandoffRecord(storage, key);
        else storage.removeItem(key);
      } catch {
        failed = true;
      }
    }
    if (!failed && storage.getItem(cleanupMarker) !== null)
      removeVerifiedHandoffRecord(storage, cleanupMarker);
    cleanupPending = failed ? reason : undefined;
  } catch {
    cleanupPending = reason;
  }
  if (cleanupPending) console.warn('Could not clear persisted tab state. Cleanup will be retried.');
}

export function ownedTabStorage(): Storage {
  return tabStorage();
}

export function registerPersistedTabStore(owner: string, close: () => void) {
  const unregister = () => {
    openStores.delete(dispose);
  };
  const dispose = () => {
    unregister();
    close();
  };
  openStores.set(dispose, owner);
  return unregister;
}

export function clearPersistedOnSignOut() {
  recoveryGeneration++;
  for (const close of openStores.keys()) close();
  clearSessionRecords('sign-out');
}

export function clearPersistedOnOwnerChange(preserveDraftRecovery: boolean) {
  recoveryGeneration++;
  for (const close of openStores.keys()) close();
  clearSessionRecords(
    strongestCleanup(preserveDraftRecovery ? 'refresh-owner-change' : 'owner-change'),
  );
}

export function retainPersistedOwner(owner: string) {
  for (const [close, current] of openStores) {
    if (current !== owner) close();
  }
}

export function persisted<State, Snapshot extends Partial<State>>(
  initialize: (set: (update: Update<State>) => void, get: () => State) => State,
  options: Persistence<State, Snapshot>,
) {
  if (!/^[a-z][a-z0-9-]*$/.test(options.name) || !options.owner)
    throw new Error('Persisted tab state requires a store name and verified owner.');
  if (!Number.isSafeInteger(options.version) || options.version < 0)
    throw new Error('Persisted tab state requires a nonnegative integer version.');

  const key = `cma:${options.name}:user:${encodeURIComponent(options.owner)}`;
  if (cleanupPending) clearSessionRecords(cleanupPending);
  let closed = false;
  let readable = !cleanupPending;
  let durable = false;
  let observedRaw: string | null;
  const storage: PersistStorage<unknown> = {
    getItem(name) {
      if (!readable) return null;
      const raw = tabStorage().getItem(name);
      observedRaw = raw;
      if (raw === null) return { version: firstOpen, state: undefined };
      const data: unknown = JSON.parse(raw);
      if (
        data === null ||
        typeof data !== 'object' ||
        !('owner' in data) ||
        data.owner !== options.owner ||
        !('version' in data) ||
        typeof data.version !== 'number' ||
        !Number.isSafeInteger(data.version) ||
        data.version < 0 ||
        data.version > options.version ||
        !('state' in data)
      )
        throw new Error('Invalid persisted tab state envelope.');
      durable = true;
      return { version: data.version, state: data.state };
    },
    setItem(name, value) {
      if (closed || !readable) return;
      try {
        const storage = tabStorage();
        if (storage.getItem(name) !== observedRaw) throw new Error('Persisted tab state changed.');
        const raw = JSON.stringify({ ...value, owner: options.owner });
        storage.setItem(name, raw);
        observedRaw = raw;
        durable = true;
      } catch {
        durable = false;
        console.warn('Could not save persisted tab state. Current edits are kept in memory.');
      }
    },
    removeItem(name) {
      tabStorage().removeItem(name);
    },
  };

  const store = createStore<State>()(
    persist<State, [], [], unknown>(
      (set, get) =>
        initialize((update) => {
          if (!closed) set(update);
        }, get),
      {
        name: key,
        version: options.version,
        storage,
        partialize: options.partialize,
        migrate: (stored, version) => options.migrate(stored, version, tabStorage()),
        merge: (stored, initial) =>
          stored === undefined ? initial : { ...initial, ...options.decode(stored) },
        onRehydrateStorage: () => (_state, error) => {
          if (error === undefined) return;
          readable = false;
          durable = false;
          console.warn('Could not restore persisted tab state. The saved record was preserved.');
        },
      },
    ),
  );

  const close = () => {
    closed = true;
    durable = false;
    unregister();
    store.setState(store.getInitialState(), true);
  };
  const unregister = registerPersistedTabStore(options.owner, close);
  return {
    getState: store.getState,
    getInitialState: store.getInitialState,
    subscribe: store.subscribe,
    isDurable: () => durable,
    close,
  };
}
