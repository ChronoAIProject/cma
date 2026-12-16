import type { Capability } from '../auth/types';

export const operatorViews = [
  { id: 'sandboxes', label: 'Sandboxes & Usage', capability: 'read_all_sandboxes' },
  { id: 'settings', label: 'Platform Settings', capability: 'configure_platform' },
] as const;

export const activityView = {
  id: 'activity',
  label: 'Activity',
  capability: 'read_activity_log',
} as const;

export function canOpenOperations(capabilities: readonly Capability[]): boolean {
  return (
    capabilities.includes(activityView.capability) ||
    operatorViews.some((view) => capabilities.includes(view.capability))
  );
}
