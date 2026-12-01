import { EFFORT_STOPS } from '../agent/settingsChoices';
import { PERMISSION_CHOICES } from '../agent/permissionModes';

export const inlineEffortChoices = EFFORT_STOPS;
export const inlinePermissionChoices = PERMISSION_CHOICES;
export const unknownEffortLabel = 'Unknown reasoning effort';
export const unknownPermissionLabel = 'Unknown permission level';

export function inlineEffortLabel(value: string): string {
  return inlineEffortChoices.find((choice) => choice.value === value)?.label ?? unknownEffortLabel;
}

export function inlinePermissionLabel(value: string): string {
  return (
    inlinePermissionChoices.find((choice) => choice.value === value)?.label ??
    unknownPermissionLabel
  );
}
