import { browserPreference } from './browserPreference';

export type Appearance = 'light' | 'dark' | 'system';

export const appearancePreference = browserPreference<Appearance>(
  'cma:appearance',
  'dark',
  (value): value is Appearance => value === 'light' || value === 'dark' || value === 'system',
);
