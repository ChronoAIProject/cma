import { createContext, useContext } from 'react';
import type { LegalTerms } from './types';

// Null holds document links while an authenticated consent check is pending.
export const ConsentDocuments = createContext<LegalTerms | null | undefined>(undefined);

export function useConsentDocuments(fallback: LegalTerms | undefined) {
  const resolved = useContext(ConsentDocuments);
  return resolved === undefined ? fallback : resolved;
}
