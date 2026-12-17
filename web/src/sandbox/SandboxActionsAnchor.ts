import { createContext, type RefObject } from 'react';

export const SandboxActionsAnchor = createContext<RefObject<HTMLButtonElement | null> | null>(null);
