import { browserPreference } from './browserPreference';

export type SystemTextSize = 'small' | 'medium' | 'large';

export const textSizePreference = browserPreference<SystemTextSize>(
  'cma:system-text-size',
  'medium',
  (value): value is SystemTextSize => value === 'small' || value === 'medium' || value === 'large',
);
