import { useId, useState, type ComponentProps } from 'react';
import { Input } from '../ui/Input';

/** Keep the accessible error aligned with the browser's numeric constraints. */
export function ValidatedNumberInput({
  error,
  invalid = false,
  describedBy,
  announceErrors = false,
  ...props
}: Omit<ComponentProps<typeof Input>, 'type' | 'ref' | 'aria-invalid' | 'aria-describedby'> & {
  readonly error?: string;
  readonly invalid?: boolean;
  readonly describedBy?: string;
  readonly announceErrors?: boolean;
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
      {announceErrors || message !== undefined ? (
        <span
          id={id}
          role={announceErrors ? 'status' : undefined}
          aria-live={announceErrors ? 'polite' : undefined}
          aria-atomic={announceErrors ? true : undefined}
          className={message === undefined ? 'sr-only' : 'operator-failure'}
        >
          {message}
        </span>
      ) : null}
    </>
  );
}
