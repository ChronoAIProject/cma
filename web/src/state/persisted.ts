import { persist, type PersistStorage } from 'zustand/middleware';
import { createStore } from 'zustand/vanilla';

// Persist only calls migrate when it sees a record with a different version.
export const firstOpen = -1;
const ownedKey = /^cma:[a-z][a-z0-9-]*:user:/;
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

function clearSessionRecords() {
  try {
    const storage = window.sessionStorage;
    const keys = Array.from({ length: storage.length }, (_, index) => storage.key(index));
    for (const key of keys) {
      if (
        key !== null &&
        (ownedKey.test(key) ||
          key.startsWith('cma.connection.') ||
          key.startsWith('cma.connection-recovery.v1.') ||
          key === 'cma.connection-same-tab.v1')
      )
        storage.removeItem(key);
    }
    cleanupPending = false;
  } catch {
    cleanupPending = true;
    console.warn('Could not clear persisted tab state. Cleanup will be retried.');
  }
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
      const raw = window.sessionStorage.getItem(name);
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
        const storage = window.sessionStorage;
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
      window.sessionStorage.removeItem(name);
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
        migrate: (stored, version) => options.migrate(stored, version, window.sessionStorage),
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
    openStores.delete(close);
    store.setState(store.getInitialState(), true);
  };
  openStores.set(close, options.owner);
  return {
    getState: store.getState,
    getInitialState: store.getInitialState,
    subscribe: store.subscribe,
    isDurable: () => durable,
    close,
  };
}
