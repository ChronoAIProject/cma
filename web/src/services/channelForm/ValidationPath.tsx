import { createContext, useContext } from 'react';
import { get, type FieldErrors } from 'react-hook-form';
import { channelFormPath, type ChannelFormValues } from './formState';

export const ValidationScope = createContext('');
export const ValidationMessageScope = createContext<FieldErrors<ChannelFormValues>>({});

export function useValidationPath(path?: string) {
  const scope = useContext(ValidationScope);
  if (!path) return undefined;
  return path.startsWith('/') ? path : scope ? `${scope}/${path}` : undefined;
}

function fieldMessage(error: unknown, matchDescendant: boolean): string | undefined {
  if (!error || typeof error !== 'object') return undefined;
  if ('message' in error && typeof error.message === 'string') return error.message;
  if ('root' in error) {
    const message = fieldMessage(error.root, false);
    if (message) return message;
  }
  if (matchDescendant) {
    for (const child of Object.values(error)) {
      const message = fieldMessage(child, true);
      if (message) return message;
    }
  }
}

export function useServerFieldError(path?: string, matchDescendant = false) {
  const errors = useContext(ValidationMessageScope);
  if (!path) return undefined;
  return fieldMessage(get(errors, channelFormPath(path).join('.')), matchDescendant);
}
