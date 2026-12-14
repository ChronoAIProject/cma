import { createContext, useContext } from 'react';

export const ValidationScope = createContext('');
export const ValidationMessageScope = createContext<ReadonlyMap<string, string>>(new Map());

export function useValidationPath(path?: string) {
  const scope = useContext(ValidationScope);
  if (!path) return undefined;
  return path.startsWith('/') ? path : `${scope}/${path}`;
}

export function useServerFieldError(path?: string, matchDescendant = false) {
  const errors = useContext(ValidationMessageScope);
  if (!path) return undefined;
  const exact = errors.get(path);
  if (exact || !matchDescendant) return exact;
  for (const [pointer, message] of errors) {
    if (pointer.startsWith(`${path}/`)) return message;
  }
}
