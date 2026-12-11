import { useId, type ComponentProps } from 'react';
import { FieldFrame } from './forms/FormField';
import { fieldDescription } from './forms/fieldBinding';
import styles from './Textarea.module.css';

type TextareaProps = Pick<
  ComponentProps<'textarea'>,
  'rows' | 'required' | 'disabled' | 'readOnly' | 'name'
> & {
  readonly label: string;
  readonly description?: string;
  readonly error?: string;
  readonly value: string;
  readonly onChange?: (value: string) => void;
};

export function Textarea({
  label,
  description,
  error,
  value,
  onChange,
  rows = 3,
  ...control
}: TextareaProps) {
  const id = useId();
  const hint = description === error ? undefined : description;

  return (
    <FieldFrame
      id={id}
      label={label}
      hint={hint}
      error={error}
      className={styles.textareaField}
      hintClassName={styles.textareaHint}
      errorClassName={styles.textareaError}
    >
      <textarea
        {...control}
        id={id}
        className={styles.textareaControl}
        rows={rows}
        value={value}
        aria-invalid={error ? true : undefined}
        aria-describedby={fieldDescription(
          hint ? id + '-hint' : undefined,
          error ? id + '-error' : undefined,
        )}
        onChange={onChange ? (event) => onChange(event.currentTarget.value) : undefined}
      />
    </FieldFrame>
  );
}
