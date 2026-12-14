import type { PlatformSettings } from '@cma/client';
import type { CancelableSpendSection } from './SpendControls';
import { budgetChanged, spendBudget, type SpendBudget } from './spendBudget';
import { validateSpendBudget, type SpendErrors } from './spendValidation';
import { SETTING_FIELD_PATHS, revertSettingDraft } from './settingsDraft';
import { settingsSections, showsSettingsItem, storedSettingSection } from './settingsSections';
import type { SettingsItemId, SettingsSection } from './settingsSections';

export function clearSpendSectionErrors(
  previous: SpendErrors,
  section: CancelableSpendSection,
  nextBudget: SpendBudget,
  ownerDayTimezones?: readonly string[],
): SpendErrors {
  const entries = Object.entries(previous).filter(([key]) => {
    if (section === 'spend_controls') return key !== 'enabled';
    if (section === 'platform_period') return !key.startsWith('platform.');
    if (section === 'owner_overrides') return key !== 'owners' && !key.startsWith('owners.');
    return key !== 'request_models' && !key.startsWith('request_models.');
  });
  const next = Object.fromEntries(entries);
  if (section === 'owner_overrides' && next.enabled) {
    const enabledError = validateSpendBudget(nextBudget, ownerDayTimezones).enabled;
    if (enabledError === undefined) delete next.enabled;
    else next.enabled = enabledError;
  }
  return next;
}

// Spend errors and edits belong to the card that edits them.
const spendErrorSettings = [
  ['platform.cloud.', 'cloud_metering'],
  ['platform.', 'platform_period'],
  ['default_policy.', 'default_owner_policy'],
  ['owners', 'owner_overrides'],
  ['request_models', 'request_models'],
] as const;
const spendErrorSetting = (key: string) =>
  spendErrorSettings.find(([prefix]) => key.startsWith(prefix))?.[1] ?? 'spend_controls';
const spendParts: Readonly<Record<string, (budget: SpendBudget) => unknown>> = {
  spend_controls: (budget) => budget.enabled,
  platform_period: ({ platform }) => platform && { ...platform, cloud: undefined },
  cloud_metering: ({ platform }) => platform?.cloud,
  default_owner_policy: (budget) => budget.default_policy,
  owner_overrides: (budget) => budget.owners,
  request_models: (budget) => budget.request_models,
};

function changedSpendSettings(before: unknown, after: unknown): string[] {
  if (!budgetChanged(before, after)) return [];
  const base = spendBudget(before);
  const draft = spendBudget(after);
  if (!base || !draft) return ['spend_controls'];
  const changed = Object.entries(spendParts)
    .filter(([, part]) => budgetChanged(part(base), part(draft)))
    .map(([id]) => id);
  return changed.length > 0 ? changed : ['spend_controls'];
}

// Labels of where a view hides the given settings: other sections, or the selected item's siblings.
function hiddenPlaces(
  section: SettingsSection,
  item: SettingsItemId | undefined,
  ids: readonly string[],
): string[] {
  return settingsSections.flatMap((entry) => {
    if (entry.id !== section)
      return ids.some((id) => storedSettingSection(id) === entry.id) ? [entry.label] : [];
    if (item === undefined) return [];
    return entry.settings
      .filter((setting) => setting.id !== item && ids.includes(setting.id))
      .map((setting) => setting.label);
  });
}

export function SettingsSectionAlerts({
  section,
  item,
  numericErrors,
  spendErrors,
}: {
  readonly section?: SettingsSection;
  readonly item?: SettingsItemId;
  readonly numericErrors: Readonly<Record<string, string>>;
  readonly spendErrors: SpendErrors;
}) {
  const spendSettings = Object.keys(spendErrors).map(spendErrorSetting);
  // Spend fields are highlighted only where their card is visible.
  const spendVisible = spendSettings.some((id) => !section || showsSettingsItem(section, item, id));
  const hasSpendFieldAlert =
    spendVisible && !spendErrors.enabled && !spendErrors.owners && !spendErrors.request_models;
  const invalid = Object.entries(SETTING_FIELD_PATHS)
    .filter(([, path]) => numericErrors[path])
    .map(([id]) => id);
  const invalidPlaces = section ? hiddenPlaces(section, item, invalid) : [];
  const spendPlaces = section ? hiddenPlaces(section, item, spendSettings) : [];
  return (
    <>
      {invalidPlaces.length > 0 && (
        <p role="alert" className="operator-failure">
          Correct the numeric fields in {invalidPlaces.join(', ')} before saving.
        </p>
      )}
      {spendPlaces.length > 0 && (
        <p role="alert" className="operator-failure">
          Review {spendPlaces.join(', ')} before saving.
        </p>
      )}
      {hasSpendFieldAlert ? (
        <p role="alert" className="operator-failure">
          Review the highlighted spend settings fields before saving.
        </p>
      ) : null}
    </>
  );
}

// Save writes the whole draft, including edits that the current view does not show.
export function UnsavedSectionsNotice({
  section,
  item,
  base,
  draft,
}: {
  readonly section?: SettingsSection;
  readonly item?: SettingsItemId;
  readonly base: PlatformSettings;
  readonly draft: PlatformSettings;
}) {
  if (!section) return null;
  const current = JSON.stringify(draft);
  const changed = Object.keys(SETTING_FIELD_PATHS).filter(
    (id) => JSON.stringify(revertSettingDraft(base, draft, id)) !== current,
  );
  changed.push(...changedSpendSettings(base.model_budget, draft.model_budget));
  const places = hiddenPlaces(section, item, changed);
  if (places.length === 0) return null;
  return (
    <p className="operator-notice">Unsaved changes in {places.join(', ')} will also be saved.</p>
  );
}
