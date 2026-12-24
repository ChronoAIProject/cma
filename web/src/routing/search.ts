/** How one parameter is written in an address. An empty string leaves it out. */
export interface Param<Value> {
  read(raw: string | null): Value;
  write(value: Value): string;
}

/** One of a closed set. The first value is the default; anything unknown reads as it. */
export function choice<const Value extends string>(
  initial: Value,
  ...others: readonly Value[]
): Param<Value> {
  return {
    read: (raw) => others.find((value) => value === raw) ?? initial,
    write: (value) => (value === initial ? '' : value),
  };
}

/** Free text, cut where the page would. */
export function text(max = Infinity): Param<string> {
  return { read: (raw) => (raw ?? '').slice(0, max), write: (value) => value };
}
