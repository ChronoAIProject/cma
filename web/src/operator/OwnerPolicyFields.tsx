import { SpendField } from './SpendField';
import { exactAmount, ownerAmounts, type OwnerBudget } from './spendBudget';
import type { SpendErrors } from './spendValidation';

export function OwnerPolicyFields({
  value,
  path,
  labelPrefix = '',
  disabled,
  errors,
  showDayTimezoneHelp,
  onChange,
}: {
  readonly value: OwnerBudget;
  readonly path: string;
  readonly labelPrefix?: string;
  readonly disabled: boolean;
  readonly errors: SpendErrors;
  readonly showDayTimezoneHelp?: boolean;
  readonly onChange: (policy: OwnerBudget, field: string) => void;
}) {
  return (
    <div className="operator-settings-grid">
      {Object.entries(ownerAmounts).map(([field, label]) => {
        const key = field as keyof typeof ownerAmounts;
        return (
          <SpendField
            key={key}
            label={labelPrefix + label}
            value={value[key]}
            disabled={disabled}
            error={errors[`${path}.${key}`]}
            numeric
            onChange={(text) => onChange({ ...value, [key]: exactAmount(text) }, `${path}.${key}`)}
          />
        );
      })}
      <SpendField
        label={labelPrefix + 'Day-boundary timezone (IANA)'}
        value={value.day_timezone}
        disabled={disabled}
        error={errors[`${path}.day_timezone`]}
        help={
          showDayTimezoneHelp
            ? 'Daily windows use this timezone. The next midnight is excluded.'
            : undefined
        }
        onChange={(day_timezone) => onChange({ ...value, day_timezone }, `${path}.day_timezone`)}
      />
    </div>
  );
}
