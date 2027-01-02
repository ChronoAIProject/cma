import { createContext, type RefCallback } from 'react';

interface SandboxActionsFocus {
  readonly attach: RefCallback<HTMLButtonElement>;
  readonly getReturnFocus: () => HTMLButtonElement | null;
}

export const SandboxActionsAnchor = createContext<SandboxActionsFocus | null>(null);
