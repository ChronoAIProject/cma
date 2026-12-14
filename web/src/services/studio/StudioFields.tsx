import { focusElement } from '../../ui/focus/focusElement';
import { useLayoutEffect, useRef, type FormEvent, type ReactNode } from 'react';
import { object, optional, records, type Fields } from '../channelForm/model';
import { pointerSegments, valueAt } from './fieldRegistry';

export type EditorFields = { value: Fields; onChange: (next: Fields) => void };

function replace(value: unknown, [key, ...rest]: string[], next: unknown): unknown {
  if (key === undefined) return next;
  if (Array.isArray(value))
    return value.map((row, index) => (String(index) === key ? replace(row, rest, next) : row));
  const fields = object(value);
  return optional(fields, key, replace(fields[key], rest, next));
}

export function bind({ value, onChange }: EditorFields, prefix = '') {
  return (path: string, label: string, fallback?: unknown) => ({
    label,
    path: prefix ? prefix + path : path.slice(1),
    value: valueAt(value, path) ?? fallback,
    onChange: (next: unknown) => {
      const segments = pointerSegments(path);
      if (segments) onChange(object(replace(value, segments, next)));
    },
  });
}

export function rows(value: unknown, onChange: (next: Fields[]) => void) {
  const items = records(value);
  return {
    items,
    add: (row: Fields) => onChange([...items, row]),
    remove: (index: number) => onChange(items.filter((_, i) => i !== index)),
  };
}

export function revealInvalidField(field: HTMLElement) {
  for (let parent = field.parentElement; parent; parent = parent.parentElement) {
    if (parent instanceof HTMLDetailsElement) parent.open = true;
  }
}

export function AdvancedFields({
  title,
  children,
  enabled = true,
}: {
  title: string;
  children: ReactNode;
  enabled?: boolean;
}) {
  const ref = useRef<HTMLDetailsElement>(null);
  const revealRequired = () => {
    if (ref.current?.querySelector(':invalid')) ref.current.open = true;
  };
  useLayoutEffect(revealRequired);
  return enabled ? (
    <details ref={ref} className="channel-advanced" onToggle={revealRequired}>
      <summary>{title}</summary>
      {children}
    </details>
  ) : (
    <>{children}</>
  );
}

export function focusInvalidField(event: FormEvent<HTMLFormElement>) {
  const first = event.currentTarget.querySelector<HTMLElement>('input:invalid, textarea:invalid');
  revealInvalidField(first ?? (event.target as HTMLElement));
  focusElement(first);
}
