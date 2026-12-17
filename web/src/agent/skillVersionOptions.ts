import { isSkillVersion } from '../profiles/validation';
import type { PickerOption } from '../ui/Picker';

export function skillVersionOptions(
  versions: readonly string[],
  selected: string | undefined,
  saved: string | undefined,
  hideInvalidSavedVersion: boolean,
) {
  const available = versions.filter(isSkillVersion);
  const savedVersion =
    saved && hideInvalidSavedVersion && !isSkillVersion(saved) ? 'unavailable' : saved;
  const version =
    savedVersion ?? (selected && available.includes(selected) ? selected : (available[0] ?? ''));
  const options: PickerOption<string>[] = available.map((value) => ({ value, label: value }));
  if (savedVersion && !available.includes(savedVersion))
    options.unshift({
      value: savedVersion,
      label:
        hideInvalidSavedVersion && !isSkillVersion(savedVersion)
          ? 'Version unavailable'
          : savedVersion,
      unavailable: 'Saved version is not in the available catalog.',
    });
  return { options, version, hasPublishedVersion: available.length > 0 };
}
