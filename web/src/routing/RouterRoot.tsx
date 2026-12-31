import { RouterContextProvider, useBlocker } from '@tanstack/react-router';
import { useSyncExternalStore, type ReactNode } from 'react';
import { askEditors, hasUnsavedWork, subscribeToGuards } from './navigationGuard';
import { router } from './router';

/** The one blocker. Without an open editor, a navigation does not wait for it. */
export function UnsavedWorkBlocker() {
  const unsaved = useSyncExternalStore(subscribeToGuards, hasUnsavedWork);
  useBlocker({ shouldBlockFn: askEditors, enableBeforeUnload: hasUnsavedWork, disabled: !unsaved });
  return null;
}

export function RouterRoot({ children }: { readonly children?: ReactNode }) {
  return (
    <RouterContextProvider router={router}>
      <UnsavedWorkBlocker />
      {children}
    </RouterContextProvider>
  );
}
