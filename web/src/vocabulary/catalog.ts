export interface Vocabulary<K extends string> {
  label(value: K): string;
  fromWire(value: unknown): string;
}

export function defineVocabulary<K extends string>(
  labels: Readonly<Record<K, string>>,
  unknownLabel: string,
): Vocabulary<K> {
  const fromWire = (value: unknown) =>
    typeof value === 'string' && Object.hasOwn(labels, value) ? labels[value as K] : unknownLabel;
  return { label: fromWire, fromWire };
}
