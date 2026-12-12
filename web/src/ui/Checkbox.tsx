import { useId, type ComponentPropsWithRef } from 'react';
import { FieldFrame } from './forms/FormField';
import { fieldDescription } from './forms/fieldBinding';
import styles from './Checkbox.module.css';

export type CheckboxProps = Pick<
  ComponentPropsWithRef<'input'>,
  'disabled' | 'name' | 'required' | 'id' | 'aria-invalid' | 'aria-describedby'
> & {
  readonly label: string;
  readonly description?: string;
  readonly checked: boolean;
  readonly indeterminate?: boolean;
  readonly onChange: (checked: boolean) => void;
};

export function Checkbox({
  label,
  description,
  checked,
  indeterminate = false,
  onChange,
  id,
  'aria-describedby': describedBy,
  ...control
}: CheckboxProps) {
  const generated = useId();
  const field = id ?? generated;

  return (
    <FieldFrame
      id={field}
      label={label}
      hint={description}
      layout="checkbox"
      className={styles.checkboxLabel}
    >
      <input
        {...control}
        id={field}
        type="checkbox"
        className={styles.checkboxControl}
        aria-labelledby={field + '-label'}
        aria-describedby={fieldDescription(
          description ? field + '-hint' : undefined,
          undefined,
          describedBy,
        )}
        checked={checked}
        ref={(node) => {
          if (node) node.indeterminate = indeterminate;
        }}
        onChange={(event) => {
          event.currentTarget.indeterminate = indeterminate;
          onChange(event.currentTarget.checked);
        }}
      />
    </FieldFrame>
  );
}
