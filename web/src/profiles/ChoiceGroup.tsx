import { useId } from 'react';

export function ChoiceGroup<Value extends string>({
  label,
  value,
  options,
  onChange,
  disabled = false,
  describedBy,
  invalid,
}: {
  readonly label: string;
  readonly value: Value;
  readonly options: readonly {
    readonly value: Value;
    readonly label: string;
    readonly disabled?: boolean;
  }[];
  readonly onChange: (value: Value) => void;
  readonly disabled?: boolean;
  readonly describedBy?: string;
  readonly invalid?: boolean;
}) {
  const name = useId();
  return (
    <div
      className="profile-choices"
      role="radiogroup"
      aria-label={label}
      aria-describedby={describedBy}
    >
      {options.map((option, index) => (
        <label key={option.value} className="profile-choices__option">
          <input
            type="radio"
            name={name}
            value={option.value}
            checked={option.value === value}
            aria-invalid={invalid && index === 0 ? true : undefined}
            disabled={disabled || option.disabled}
            onChange={() => onChange(option.value)}
          />
          <span>{option.label}</span>
        </label>
      ))}
    </div>
  );
}
