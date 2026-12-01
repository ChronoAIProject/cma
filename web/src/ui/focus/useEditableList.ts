import { useId, useState } from 'react';

interface ListSnapshot<T> {
  readonly values: readonly T[];
  readonly keys: readonly string[];
}

function hasSameValues<T>(left: readonly T[], right: readonly T[]): boolean {
  return (
    left.length === right.length && left.every((value, index) => Object.is(value, right[index]))
  );
}

/** Keep editor identity local while publishing the original controlled value shape. */
export function useEditableList<T>(values: readonly T[], onChange: (values: T[]) => void) {
  const prefix = useId();
  const [snapshot, setSnapshot] = useState<ListSnapshot<T>>(() => ({
    values,
    keys: values.map((_, index) => `${prefix}-${index}`),
  }));
  const [nextId, setNextId] = useState(values.length);
  const [proposed, setProposed] = useState<ListSnapshot<T>>();

  let keys = snapshot.keys;
  if (values !== snapshot.values) {
    if (proposed && hasSameValues(values, proposed.values)) {
      keys = proposed.keys;
    } else {
      // An external replacement may copy values, and duplicate values are legal.
      const previousKeys = new Map<T, string[]>();
      snapshot.values.forEach((value, index) => {
        const key = snapshot.keys[index];
        if (!key) return;
        const matching = previousKeys.get(value);
        if (matching) matching.push(key);
        else previousKeys.set(value, [key]);
      });
      let id = nextId;
      keys = values.map((value) => previousKeys.get(value)?.shift() ?? `${prefix}-${id++}`);
      if (id !== nextId) setNextId(id);
    }
    setSnapshot({ values, keys });
    setProposed(undefined);
  }

  const change = (nextValues: T[], nextKeys: readonly string[]) => {
    setProposed({ values: nextValues, keys: nextKeys });
    onChange(nextValues);
  };
  return {
    keys,
    update: (index: number, value: T) =>
      change(
        values.map((item, position) => (position === index ? value : item)),
        keys,
      ),
    remove: (index: number) =>
      change(
        values.filter((_, position) => position !== index),
        keys.filter((_, position) => position !== index),
      ),
    add: (value: T) => {
      setNextId(nextId + 1);
      change([...values, value], [...keys, `${prefix}-${nextId}`]);
    },
  };
}
