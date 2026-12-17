import { useLayoutEffect, useRef } from 'react';
import { Button } from '../ui/Button';
import { SpendField } from './SpendField';
import { OwnerPolicyFields } from './OwnerPolicyFields';
import { OwnerOverridesEditor, RequestModelsEditor } from './SpendPolicyLists';
import type { SettingEditor } from './settingsEditors';
import {
  blankOwner,
  blankPlatform,
  blankCloud,
  cloudAmounts,
  exactAmount,
  platformAmounts,
  spendBudget,
  type SpendBudget,
} from './spendBudget';
import type { ChangeSpendBudget, SpendErrors } from './spendValidation';

export type CancelableSpendSection =
  'spend_controls' | 'platform_period' | 'owner_overrides' | 'request_models';

function PlatformPeriodEditor({
  budget,
  disabled,
  errors,
  onChange,
}: {
  readonly budget: SpendBudget;
  readonly disabled: boolean;
  readonly errors: SpendErrors;
  readonly onChange: ChangeSpendBudget;
}) {
  const fieldsRef = useRef<HTMLDivElement>(null);
  const focusFields = useRef(false);
  useLayoutEffect(() => {
    if (!focusFields.current || !budget.platform) return;
    focusFields.current = false;
    fieldsRef.current?.querySelector<HTMLInputElement>('input')?.focus();
  }, [budget.platform]);

  if (!budget.platform) {
    return (
      <Button
        variant="outline"
        size="sm"
        disabled={disabled}
        onClick={() => {
          focusFields.current = true;
          onChange({ ...budget, platform: blankPlatform() });
        }}
      >
        Configure platform period
      </Button>
    );
  }

  return (
    <div className="operator-settings-grid" ref={fieldsRef}>
      {Object.entries(platformAmounts).map(([field, label]) => {
        const key = field as keyof typeof platformAmounts;
        return (
          <SpendField
            key={key}
            label={label}
            value={budget.platform![key]}
            disabled={disabled}
            error={errors[`platform.${key}`]}
            numeric
            onChange={(value) =>
              onChange(
                { ...budget, platform: { ...budget.platform!, [key]: exactAmount(value) } },
                `platform.${key}`,
              )
            }
          />
        );
      })}
      {(['period_start', 'period_end'] as const).map((key) => (
        <SpendField
          key={key}
          label={
            key === 'period_start' ? 'Period start (inclusive, UTC)' : 'Period end (exclusive, UTC)'
          }
          value={budget.platform![key]}
          disabled={disabled}
          error={errors[`platform.${key}`]}
          onChange={(value) =>
            onChange(
              { ...budget, platform: { ...budget.platform!, [key]: value } },
              `platform.${key}`,
            )
          }
        />
      ))}
    </div>
  );
}

export function spendEditors({
  value,
  persisted,
  disabled,
  writesAvailable,
  requestWritesAvailable,
  platformWritesAvailable,
  showDayTimezoneHelp,
  errors,
  onChange,
  onCancelSection,
}: {
  readonly value: unknown;
  readonly persisted?: SpendBudget;
  readonly disabled: boolean;
  readonly writesAvailable: boolean;
  readonly requestWritesAvailable: boolean;
  readonly platformWritesAvailable: boolean;
  readonly showDayTimezoneHelp?: boolean;
  readonly errors: SpendErrors;
  readonly onChange: ChangeSpendBudget;
  readonly onCancelSection?: (section: CancelableSpendSection, budget: SpendBudget) => void;
}): Record<string, SettingEditor> {
  const budget = spendBudget(value);
  const unavailable = 'This server does not expose the supported spend-controls configuration.';
  const readOnly = writesAvailable
    ? undefined
    : 'Saving spend controls is not available yet. Current values remain readable.';
  if (!budget)
    return Object.fromEntries(
      [
        'spend_controls',
        'platform_period',
        'cloud_metering',
        'default_owner_policy',
        'owner_overrides',
        'request_models',
      ].map((key) => [key, { readOnly: unavailable }]),
    );

  const requestEditable = writesAvailable && requestWritesAvailable;
  return {
    spend_controls: {
      readOnly,
      showCancel: writesAvailable,
      onCancel:
        writesAvailable && onCancelSection
          ? () =>
              onCancelSection(
                'spend_controls',
                persisted ? { ...budget, enabled: persisted.enabled } : budget,
              )
          : undefined,
      editor: (
        <>
          <label className="operator-switch">
            <input
              type="checkbox"
              checked={budget.enabled}
              disabled={disabled}
              onChange={(event) => onChange({ ...budget, enabled: event.target.checked })}
            />
            Enable spend controls
          </label>
          {errors.enabled ? (
            <p role="alert" className="operator-failure">
              {errors.enabled}
            </p>
          ) : null}
        </>
      ),
    },
    platform_period: {
      readOnly,
      editor: (
        <PlatformPeriodEditor
          budget={budget}
          disabled={disabled}
          errors={errors}
          onChange={onChange}
        />
      ),
      showCancel: persisted?.platform === undefined && budget.platform !== undefined,
      onCancel:
        persisted?.platform === undefined && onCancelSection
          ? () => {
              if (!budget.platform) return;
              const next = { ...budget };
              delete next.platform;
              onCancelSection('platform_period', next);
            }
          : undefined,
    },
    cloud_metering: {
      readOnly:
        readOnly ??
        (!platformWritesAvailable
          ? 'Saving cloud metering is not available yet. Current values remain readable.'
          : !budget.platform
            ? 'Configure and save the platform period first.'
            : undefined),
      editor:
        budget.platform &&
        (budget.platform.cloud ? (
          <>
            <div className="operator-settings-grid">
              {Object.entries(cloudAmounts).map(([field, label]) => {
                const key = field as keyof typeof cloudAmounts;
                return (
                  <SpendField
                    key={key}
                    label={label}
                    value={budget.platform!.cloud![key]}
                    disabled={disabled || !platformWritesAvailable}
                    error={errors[`platform.cloud.${key}`]}
                    numeric
                    onChange={(value) =>
                      onChange(
                        {
                          ...budget,
                          platform: {
                            ...budget.platform!,
                            cloud: { ...budget.platform!.cloud!, [key]: exactAmount(value) },
                          },
                        },
                        `platform.cloud.${key}`,
                      )
                    }
                  />
                );
              })}
            </div>
            <Button
              variant="danger"
              size="sm"
              placement="operator-spend-action"
              disabled={disabled || !platformWritesAvailable}
              onClick={() =>
                onChange({ ...budget, platform: { ...budget.platform!, cloud: undefined } })
              }
            >
              Remove cloud metering
            </Button>
          </>
        ) : (
          <Button
            variant="outline"
            size="sm"
            disabled={disabled || !platformWritesAvailable}
            onClick={() =>
              onChange({ ...budget, platform: { ...budget.platform!, cloud: blankCloud() } })
            }
          >
            Configure cloud metering
          </Button>
        )),
    },
    default_owner_policy: {
      readOnly,
      editor: budget.default_policy ? (
        <>
          <OwnerPolicyFields
            value={budget.default_policy}
            showDayTimezoneHelp={showDayTimezoneHelp}
            path="default_policy"
            disabled={disabled}
            errors={errors}
            onChange={(default_policy, field) => onChange({ ...budget, default_policy }, field)}
          />
          <Button
            variant="danger"
            size="sm"
            placement="operator-spend-action"
            disabled={disabled}
            onClick={() => {
              const next = { ...budget };
              delete next.default_policy;
              onChange(next);
            }}
          >
            Remove default owner policy
          </Button>
        </>
      ) : (
        <Button
          variant="outline"
          size="sm"
          disabled={disabled}
          onClick={() => onChange({ ...budget, default_policy: blankOwner() })}
        >
          Configure default owner policy
        </Button>
      ),
    },
    owner_overrides: {
      readOnly,
      showCancel: writesAvailable,
      onCancel:
        writesAvailable && onCancelSection
          ? () =>
              onCancelSection('owner_overrides', {
                ...budget,
                owners: structuredClone(persisted?.owners ?? []),
              })
          : undefined,
      editor: (
        <OwnerOverridesEditor
          budget={budget}
          showDayTimezoneHelp={showDayTimezoneHelp}
          disabled={disabled}
          errors={errors}
          onChange={onChange}
        />
      ),
    },
    request_models: {
      readOnly:
        readOnly ??
        (!requestWritesAvailable
          ? 'Saving request models is not available yet. Current models remain readable.'
          : undefined),
      showCancel: requestEditable,
      onCancel:
        requestEditable && onCancelSection
          ? () => {
              const next = { ...budget };
              if (persisted && Object.hasOwn(persisted, 'request_models')) {
                next.request_models = structuredClone(persisted.request_models);
              } else {
                delete next.request_models;
              }
              onCancelSection('request_models', next);
            }
          : undefined,
      editor: (
        <RequestModelsEditor
          budget={budget}
          disabled={disabled}
          requestWritesAvailable={requestWritesAvailable}
          errors={errors}
          onChange={onChange}
        />
      ),
    },
  };
}
