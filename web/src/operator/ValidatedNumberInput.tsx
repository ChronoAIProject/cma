import { useId, useState, type ComponentProps } from 'react';
import { Input } from '../ui/Input';

/** Keep the accessible error aligned with the browser's numeric constraints. */
export function ValidatedNumberInput({
  error,
  invalid = false,
  describedBy,
  ...props
}: Omit<ComponentProps<typeof Input>, 'type' | 'ref' | 'aria-invalid' | 'aria-describedby'> & {
  readonly error?: string;
  readonly invalid?: boolean;
  readonly describedBy?: string;
}) {
  const id = useId();
  const [nativeError, setNativeError] = useState<string>();
  const message = error ?? nativeError;
  const ariaDescribedBy = [message === undefined ? undefined : id, describedBy]
    .filter(Boolean)
    .join(' ');
  return (
    <>
      <Input
        {...props}
        type="number"
        ref={(input) => {
          // Recheck after controlled values or constraints change, including reset.
          if (input) setNativeError(input.validationMessage || undefined);
        }}
        aria-invalid={invalid || message !== undefined}
        aria-describedby={ariaDescribedBy || undefined}
      />
      {message === undefined ? null : (
        <span id={id} className="operator-failure">
          {message}
        </span>
      )}
    </>
  );
}
