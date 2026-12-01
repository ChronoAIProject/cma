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
  const [snapshot, setSnapshot] = useState<ListSnapshot<T> & { readonly scope: number }>(() => ({
    values,
    scope: 0,
    keys: values.map((_, index) => `${prefix}-${index}`),
  }));
  const [nextId, setNextId] = useState(values.length);
  const [proposed, setProposed] = useState<ListSnapshot<T>>();

  let { keys, scope } = snapshot;
  if (values !== snapshot.values) {
    if (proposed && hasSameValues(values, proposed.values)) {
      keys = proposed.keys;
    } else if (!hasSameValues(values, snapshot.values)) {
      // A replacement draft has no row identity in common with the prior editor.
      keys = values.map((_, index) => `${prefix}-${nextId + index}`);
      setNextId(nextId + values.length);
      scope += 1;
    }
    setSnapshot({ values, keys, scope });
    setProposed(undefined);
  }

  const change = (nextValues: T[], nextKeys: readonly string[]) => {
    setProposed({ values: nextValues, keys: nextKeys });
    onChange(nextValues);
  };
  return {
    keys,
    scope,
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
