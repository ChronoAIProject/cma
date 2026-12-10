import type { CancelableSpendSection } from './SpendControls';
import type { SpendBudget } from './spendBudget';
import { validateSpendBudget, type SpendErrors } from './spendValidation';
import { SETTING_FIELD_PATHS } from './settingsDraft';
import { settingsSections, storedSettingSection, type SettingsSection } from './settingsSections';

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

export function SettingsSectionAlerts({
  section,
  numericErrors,
  spendErrors,
}: {
  readonly section?: SettingsSection;
  readonly numericErrors: Readonly<Record<string, string>>;
  readonly spendErrors: SpendErrors;
}) {
  const hasSpendErrors = Object.keys(spendErrors).length > 0;
  const hasSpendFieldAlert =
    hasSpendErrors && !spendErrors.enabled && !spendErrors.owners && !spendErrors.request_models;
  const invalidSections = settingsSections.filter(
    (item) =>
      item.id !== section &&
      Object.entries(SETTING_FIELD_PATHS).some(
        ([id, path]) => storedSettingSection(id) === item.id && numericErrors[path],
      ),
  );
  return (
    <>
      {section && invalidSections.length > 0 && (
        <p role="alert" className="operator-failure">
          Correct the numeric fields in {invalidSections.map((item) => item.label).join(', ')}{' '}
          before saving.
        </p>
      )}
      {section && section !== 'service-configuration' && hasSpendErrors && (
        <p role="alert">Review Service configuration and spend before saving.</p>
      )}
      {hasSpendFieldAlert ? (
        <p role="alert" className="operator-failure">
          Review the highlighted spend settings fields before saving.
        </p>
      ) : null}
    </>
  );
}
