import { useId, useState } from 'react';

interface ListSnapshot<T> {
  readonly values: readonly T[];
  readonly keys: readonly string[];
}

function hasSameValues<T>(
  left: readonly T[],
  right: readonly T[],
  equal: (left: T, right: T) => boolean,
): boolean {
  return left.length === right.length && left.every((value, index) => equal(value, right[index]!));
}

/** Keep editor identity local while publishing the original controlled value shape. */
export function useEditableList<T, Edit = undefined>(
  values: readonly T[],
  onChange: (values: T[], edit?: Edit) => void,
  equal: (left: T, right: T) => boolean = Object.is,
) {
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
    if (proposed && hasSameValues(values, proposed.values, equal)) {
      keys = proposed.keys;
    } else if (!hasSameValues(values, snapshot.values, equal)) {
      // A replacement draft has no row identity in common with the prior editor.
      keys = values.map((_, index) => `${prefix}-${nextId + index}`);
      setNextId(nextId + values.length);
      scope += 1;
    }
    setSnapshot({ values, keys, scope });
    setProposed(undefined);
  }

  const change = (nextValues: T[], nextKeys: readonly string[], edit?: Edit) => {
    setProposed({ values: nextValues, keys: nextKeys });
    if (edit === undefined) onChange(nextValues);
    else onChange(nextValues, edit);
  };
  return {
    keys,
    scope,
    moveUp: (index: number) => {
      if (index < 1 || index >= values.length) return;
      const nextValues = [...values];
      const nextKeys = [...keys];
      [nextValues[index - 1], nextValues[index]] = [nextValues[index]!, nextValues[index - 1]!];
      [nextKeys[index - 1], nextKeys[index]] = [nextKeys[index]!, nextKeys[index - 1]!];
      change(nextValues, nextKeys);
    },
    update: (index: number, value: T, edit?: Edit) =>
      change(
        values.map((item, position) => (position === index ? value : item)),
        keys,
        edit,
      ),
    remove: (index: number, edit?: Edit) =>
      change(
        values.filter((_, position) => position !== index),
        keys.filter((_, position) => position !== index),
        edit,
      ),
    add: (value: T) => {
      setNextId(nextId + 1);
      change([...values, value], [...keys, `${prefix}-${nextId}`]);
    },
  };
}
