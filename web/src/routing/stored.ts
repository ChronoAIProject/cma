/** Reads one value of a history entry. `undefined` makes the whole record unreadable. */
export type Stored<Value> = (value: unknown) => Value | undefined;

export function storedChoice<const Value extends string>(
  ...values: readonly Value[]
): Stored<Value> {
  return (stored) => values.find((value) => value === stored);
}

export function storedText(max = Infinity): Stored<string> {
  return (stored) => (typeof stored === 'string' && stored.length <= max ? stored : undefined);
}
