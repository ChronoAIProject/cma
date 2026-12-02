import type { ReactNode } from 'react';
import { FieldFrame } from '../ui/forms/FormField';
import { fieldDescription as describeField } from '../ui/forms/fieldBinding';

export function Field({
  id,
  label,
  help,
  error,
  children,
}: {
  readonly id: string;
  readonly label: string;
  readonly help: string;
  readonly error?: string;
  readonly children: ReactNode;
}) {
  return (
    <FieldFrame
      id={id}
      label={label}
      hint={help}
      error={error}
      className="profile-field"
      hintClassName="profile-field__help"
      errorClassName="profile-field__error"
      hintSuffix="help"
    >
      {children}
    </FieldFrame>
  );
}

export function fieldDescription(id: string, error?: string): string {
  return describeField(`${id}-help`, error === undefined ? undefined : `${id}-error`);
}
