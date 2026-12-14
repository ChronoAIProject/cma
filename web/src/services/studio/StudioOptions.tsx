import { useId, type ReactNode } from 'react';
import { IconCheckOutline14 } from '../../ui/icons';

export interface StudioOption {
  readonly value: string;
  readonly label: string;
  readonly description?: string;
  readonly icon?: ReactNode;
  readonly unavailable?: string;
}

export function StudioOptions({
  label,
  value,
  options,
  onChange,
  className,
  path,
}: {
  label: string;
  value: unknown;
  options: readonly StudioOption[];
  onChange: (value: string) => void;
  className?: string;
  path?: string;
}) {
  const name = useId();
  return (
    <fieldset
      className={['studio-options', className].filter(Boolean).join(' ')}
      data-validation-path={path}
    >
      <legend>{label}</legend>
      {options.map((option, index) => {
        const detail = option.unavailable ?? option.description;
        const detailId = name + '-' + index;
        return (
          <label key={option.value}>
            <input
              type="radio"
              name={name}
              aria-label={option.label}
              aria-describedby={detail ? detailId : undefined}
              checked={option.value === value}
              disabled={Boolean(option.unavailable)}
              onChange={() => onChange(option.value)}
            />
            {option.icon && <span className="studio-options__icon">{option.icon}</span>}
            <span>
              <strong>{option.label}</strong>
              {detail && <small id={detailId}>{detail}</small>}
            </span>
            {option.value === value && (
              <span className="studio-options__selected" aria-hidden="true">
                <IconCheckOutline14 />
              </span>
            )}
          </label>
        );
      })}
    </fieldset>
  );
}
