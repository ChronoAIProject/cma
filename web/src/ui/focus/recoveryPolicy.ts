export function recoveryOrder<K>(
  key: K,
  previous: readonly K[],
  current: readonly K[],
): readonly K[] {
  const available = new Set(current);
  if (available.has(key)) return [key];

  const index = previous.indexOf(key);
  if (index < 0) return [];
  return [...previous.slice(index + 1), ...previous.slice(0, index).reverse()].filter((item) =>
    available.has(item),
  );
}
