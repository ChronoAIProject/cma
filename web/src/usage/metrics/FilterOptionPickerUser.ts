import type { UsageFilterOptions } from '@cma/client';

type Option = UsageFilterOptions['items'][number];

/** The directory and account panel must never fall back to the subject as a name. */
export function userOption(option: Option): Option | undefined {
  const label = option.label.trim();
  if (!option.value.trim() || !label || label.includes(option.value)) return;
  return {
    value: option.value,
    label: label === 'Unnamed owner' ? 'Unnamed user' : label,
    disambiguator: option.disambiguator?.includes(option.value) ? undefined : option.disambiguator,
  };
}
