export type TabStorage = Pick<Storage, 'getItem' | 'setItem' | 'removeItem' | 'key' | 'length'>;

/**
 * One group of records of this tab. Only this tab writes them, so a copy in memory stays
 * correct as long as every write goes through here.
 */
export interface TabRecords {
  /** The tab's storage. Whatever passes through is remembered. Commands use this. */
  readonly stored: TabStorage;
  /** The same records from memory. Rendering uses this and never reads storage. */
  readonly remembered: TabStorage;
  /** Reads the whole group once, when a conversation opens. */
  load(): void;
  /** Forgets the group even if storage then refuses to delete it. */
  forget(): void;
}

const tabs = new WeakMap<TabStorage, Map<string, TabRecords>>();

/** One copy per storage and group, shared by every handle on it. */
export function tabRecords(storage: TabStorage, prefix: string): TabRecords {
  const groups = tabs.get(storage) ?? new Map<string, TabRecords>();
  tabs.set(storage, groups);
  const records = groups.get(prefix) ?? createRecords(storage, prefix);
  groups.set(prefix, records);
  return records;
}

function createRecords(storage: TabStorage, prefix: string): TabRecords {
  const memory = new Map<string, string>();
  const remember = (key: string, value: string | null) => {
    if (!key.startsWith(prefix)) return;
    if (value === null) memory.delete(key);
    else memory.set(key, value);
  };
  const stored: TabStorage = {
    get length() {
      return storage.length;
    },
    key: (index) => storage.key(index),
    getItem(key) {
      const value = storage.getItem(key);
      remember(key, value);
      return value;
    },
    setItem(key, value) {
      storage.setItem(key, value);
      remember(key, value);
    },
    removeItem(key) {
      storage.removeItem(key);
      remember(key, null);
    },
  };
  return {
    stored,
    remembered: {
      get length() {
        return memory.size;
      },
      key: (index) => [...memory.keys()][index] ?? null,
      getItem: (key) => memory.get(key) ?? null,
      setItem: stored.setItem,
      removeItem: stored.removeItem,
    },
    load() {
      const keys = Array.from({ length: storage.length }, (_, index) => storage.key(index));
      memory.clear();
      for (const key of keys) if (key?.startsWith(prefix)) remember(key, storage.getItem(key));
    },
    forget: () => memory.clear(),
  };
}
