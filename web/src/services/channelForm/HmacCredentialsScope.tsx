import { createContext, useContext, type ReactNode } from 'react';
import { hmacReferenceErrors } from '../studio/contracts/credentials';
import type { Fields } from './model';
import { useValidationPath } from './ValidationPath';

const Context = createContext<ReadonlyMap<string, string> | undefined>(undefined);

export function HmacCredentialsScope({
  draft,
  value,
  create,
  saved,
  children,
}: {
  draft: Fields;
  value: Fields;
  create: boolean;
  saved?: Fields;
  children: ReactNode;
}) {
  return <Context value={hmacReferenceErrors(draft, value, create, saved)}>{children}</Context>;
}

export function useHmacReferenceError(path: string) {
  const errors = useContext(Context);
  const absolutePath = useValidationPath(path);
  return absolutePath ? errors?.get(absolutePath) : undefined;
}

export const useHmacReferenceErrors = () => useContext(Context);
