import { createContext } from 'react';
import type { LegalTerms } from './types';

// Null holds document links while an authenticated consent check is pending.
export const ConsentDocuments = createContext<LegalTerms | null | undefined>(undefined);
