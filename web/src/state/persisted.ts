import { persist, type PersistStorage } from 'zustand/middleware';
import { createStore } from 'zustand/vanilla';
import { isNavigationFiltersKey, usageReturnKey } from './navigationStorageKeys';

/** Read lazily so callers can handle a browser that denies tab storage access. */
export function tabStorage(): Storage {
  return window.sessionStorage;
}

/** Browser-wide preferences and sign-out notices keep their local lifetime. */
export function browserStorage(): Storage {
  return window.localStorage;
}

// Persist only calls migrate when it sees a record with a different version.
export const firstOpen = -1;
const ownedKey = /^cma:[a-z][a-z0-9-]*:user:/;
export const agentShareHandoffPrefix = 'cma:agent-share:';
export const documentShareHandoffPrefix = 'cma:document-share:';
export const botSetupHandoffKey = 'cma:bot-father-draft:v2';
export const legacyBotSetupHandoffKey = 'cma:bot-father-draft:v1';
const openStores = new Map<() => void, string>();
let cleanupPending = false;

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
  }
}

function clearSessionRecords() {
  try {
    const storage = tabStorage();
    const keys = Array.from({ length: storage.length }, (_, index) => storage.key(index));
    for (const key of keys) {
      if (key !== null && isVerifiedHandoffKey(key)) {
        removeVerifiedHandoffRecord(storage, key);
      } else if (
        key !== null &&
        (ownedKey.test(key) ||
          key.startsWith(agentShareHandoffPrefix) ||
          key.startsWith('cma.connection.') ||
          key.startsWith('cma.connection-recovery.v1.') ||
          key === 'cma.connection-same-tab.v1' ||
          isNavigationFiltersKey(key) ||
          key === usageReturnKey)
      )
        storage.removeItem(key);
    }
    cleanupPending = false;
  } catch {
    cleanupPending = true;
    console.warn('Could not clear persisted tab state. Cleanup will be retried.');
  }
}

export function sessionRecordsReadable(): boolean {
  return !cleanupPending;
}

export function ownedTabStorage(): Storage {
  // Do not reopen a signed-out session's records while deletion is still refused.
  if (cleanupPending) clearSessionRecords();
  if (cleanupPending) throw new Error('Persisted tab cleanup is pending.');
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
  for (const close of openStores.keys()) close();
  clearSessionRecords();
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
  if (cleanupPending) clearSessionRecords();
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
