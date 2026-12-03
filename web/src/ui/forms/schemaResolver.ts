import { set, type FieldErrors, type FieldValues, type Resolver } from 'react-hook-form';
import { ProtocolError } from '../../api-client/errors';
import type { Parser } from '../../api-client/schema';

function errorLocation(error: ProtocolError, value: unknown): string {
  const path: string[] = [];
  let current = error;
  let input = value;
  while (current.cause instanceof ProtocolError) {
    // Object parsers prepend a field to the original error. Array parsers
    // preserve the error but omit the element index, so stop at that array.
    if (Array.isArray(input)) return [...path, 'root'].join('.');
    const cause = current.cause;
    const suffix = `: ${cause.message}`;
    if (!current.message.endsWith(suffix)) break;
    const key = current.message.slice(0, -suffix.length);
    // Only identifier-shaped schema keys can be represented unambiguously
    // using React Hook Form's dotted paths.
    if (!/^[a-zA-Z_][a-zA-Z0-9_]*$/.test(key)) break;
    if (['__proto__', 'constructor', 'prototype', 'root'].includes(key)) break;
    path.push(key);
    input =
      input !== null && typeof input === 'object' && Object.hasOwn(input, key)
        ? (input as Record<string, unknown>)[key]
        : undefined;
    current = cause;
  }
  if (Array.isArray(input)) return [...path, 'root'].join('.');
  return path.length === 0 ? 'root.schema' : path.join('.');
}

/**
 * Spike: map the first wire-shape failure to the deepest known field.
 * The existing parser contract cannot identify an invalid array element or
 * collect other failures after the first throw.
 */
export function schemaResolver<Input extends FieldValues, Output extends FieldValues>(
  parse: Parser<Output>,
): Resolver<Input, unknown, Output> {
  return (values) => {
    try {
      return { values: parse(values), errors: {} };
    } catch (cause) {
      if (!(cause instanceof ProtocolError)) throw cause;
      const errors: FieldErrors<Input> = {};
      set(errors, errorLocation(cause, values), {
        type: 'schema',
        message: 'Check this value.',
      });
      return { values: {}, errors };
    }
  };
}
