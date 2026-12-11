import type { Capability } from '../auth/types';

export const operatorViews = [
  { id: 'sandboxes', label: 'Sandboxes & Usage', capability: 'read_all_sandboxes' },
  { id: 'settings', label: 'Platform Settings', capability: 'configure_platform' },
  { id: 'activity', label: 'Activity', capability: 'read_activity_log' },
] as const;

export function canOpenOperations(capabilities: readonly Capability[]): boolean {
  return operatorViews.some((view) => capabilities.includes(view.capability));
}
