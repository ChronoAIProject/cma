import type { PermissionLevel, ThinkingEffort } from '@cma/client';
import { defineVocabulary } from './catalog';

export const effortWords = {
  minimal: 'Minimal',
  low: 'Low',
  medium: 'Medium',
  high: 'High',
  x_high: 'Very high',
} as const satisfies Record<ThinkingEffort, string>;

export const permissionWords = {
  guarded: 'Guarded',
  autonomous: 'Autonomous',
} as const satisfies Record<PermissionLevel, string>;

export const unknownEffortLabel = 'Unknown reasoning effort';
export const unknownPermissionLabel = 'Unknown permission level';

export const effort = defineVocabulary(effortWords, unknownEffortLabel);
export const permission = defineVocabulary(permissionWords, unknownPermissionLabel);
