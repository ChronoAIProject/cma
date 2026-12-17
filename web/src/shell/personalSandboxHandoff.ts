import { createContext } from 'react';

export const PersonalSandboxHandoff = createContext<
  ((viewerId: string, authEpoch: number) => boolean) | undefined
>(undefined);
