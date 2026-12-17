import { useStore } from 'zustand';
import { persist, type PersistStorage } from 'zustand/middleware';
import { createStore } from 'zustand/vanilla';
import { browserStorage } from './persisted';

interface Preference<Value> {
  readonly value: Value | undefined;
}

// Browser-wide scalar preferences share their wire format with the inline boot reader.
export function browserPreference<Value extends string>(
  key: string,
  fallback: Value,
  valid: (value: unknown) => value is Value,
) {
  let transient: Value | undefined;
  function readSelection(): Value | undefined {
    if (transient !== undefined) return transient;
    try {
      const saved = browserStorage().getItem(key);
      return valid(saved) ? saved : undefined;
    } catch {
      return undefined;
    }
  }

  const storage: PersistStorage<Preference<Value>> = {
    getItem: () => ({ state: { value: readSelection() } }),
    setItem: (name, { state }) => {
      if (state.value === undefined) return;
      try {
        browserStorage().setItem(name, state.value);
        transient = undefined;
      } catch {
        transient = state.value;
        console.warn('Could not save a browser preference. The current tab retains the choice.');
      }
    },
    removeItem: (name) => browserStorage().removeItem(name),
  };
  const store = createStore<Preference<Value>>()(
    persist<Preference<Value>>(() => ({ value: undefined }), { name: key, storage }),
  );

  return {
    read: () => readSelection() ?? fallback,
    set: (value: Value) => store.setState({ value }),
    useValue: () => useStore(store, (state) => state.value ?? fallback),
    useSelection: () => useStore(store, (state) => state.value),
    start: (apply?: (value: Value) => void) => {
      const refresh = () => void store.persist.rehydrate();
      const unsubscribe = apply && store.subscribe(({ value }) => apply(value ?? fallback));
      const sync = (event: StorageEvent) => {
        if (event.key !== key && event.key !== null) return;
        if (event.storageArea !== null && event.storageArea !== browserStorage()) return;
        transient = undefined;
        refresh();
      };
      window.addEventListener('storage', sync);
      refresh();
      return () => {
        unsubscribe?.();
        window.removeEventListener('storage', sync);
      };
    },
  };
}
