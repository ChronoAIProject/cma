import { useEffect, useId, useRef } from 'react';
import { Input } from '../ui/Input';
import type { Amount } from './spendBudget';

export function SpendField({
  label,
  value,
  disabled,
  error,
  help,
  numeric = false,
  onChange,
}: {
  readonly label: string;
  readonly value: Amount;
  readonly disabled: boolean;
  readonly error?: string;
  readonly help?: string;
  readonly numeric?: boolean;
  readonly onChange: (value: string) => void;
}) {
  const id = useId();
  const inputRef = useRef<HTMLInputElement>(null);
  useEffect(() => {
    inputRef.current?.setCustomValidity(error ?? '');
  }, [error]);
  return (
    <label className="operator-field">
      <span>{label}</span>
      <Input
        ref={inputRef}
        aria-label={label}
        type="text"
        inputMode={numeric ? 'numeric' : undefined}
        value={value}
        disabled={disabled}
        aria-required="true"
        aria-invalid={!!error}
        aria-describedby={error ? id : help ? `${id}-help` : undefined}
        onChange={(event) => onChange(event.target.value)}
      />
      {help ? <span id={`${id}-help`}>{help}</span> : null}
      {error ? (
        <span id={id} className="operator-failure">
          {error}
        </span>
      ) : null}
    </label>
  );
}
