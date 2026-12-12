import { useId } from 'react';
import { FieldFrame } from './forms/FormField';
import { fieldDescription } from './forms/fieldBinding';
import styles from './Switch.module.css';

export function Switch({
  label,
  description,
  checked,
  disabled,
  onChange,
}: {
  readonly label: string;
  readonly description?: string;
  readonly checked: boolean;
  readonly disabled?: boolean;
  readonly onChange: (checked: boolean) => void;
}) {
  const id = useId();

  return (
    <FieldFrame
      id={id}
      label={label}
      hint={description}
      layout="checkbox"
      className={styles.switchLabel}
    >
      <input
        id={id}
        type="checkbox"
        role="switch"
        className={styles.switchTrack}
        checked={checked}
        disabled={disabled}
        aria-labelledby={id + '-label'}
        aria-describedby={fieldDescription(description ? id + '-hint' : undefined)}
        onChange={(event) => onChange(event.currentTarget.checked)}
      />
    </FieldFrame>
  );
}
