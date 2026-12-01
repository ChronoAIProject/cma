import { useId, type ReactElement, type ReactNode } from 'react';
import { Presence } from '../Presence';
import {
  fieldDescription,
  useFieldValidity,
  type FieldRevision,
  type FieldState,
} from './fieldBinding';

interface FieldFrameProps {
  readonly id: string;
  readonly label: string;
  readonly hint?: string;
  readonly error?: string;
  readonly className?: string;
  readonly hintClassName?: string;
  readonly errorClassName?: string;
  readonly errorFirst?: boolean;
  readonly announceError?: boolean;
  readonly hintSuffix?: string;
  readonly 'data-validation-path'?: string;
  readonly children: ReactNode;
}

export function FieldFrame({
  id,
  label,
  hint,
  error,
  className,
  hintClassName,
  errorClassName,
  errorFirst,
  announceError,
  hintSuffix = 'hint',
  'data-validation-path': validationPath,
  children,
}: FieldFrameProps) {
  const hintElement = hint ? (
    <p id={`${id}-${hintSuffix}`} className={hintClassName}>
      {hint}
    </p>
  ) : null;
  const errorElement = error ? (
    <p id={`${id}-error`} className={errorClassName} role={announceError ? 'alert' : undefined}>
      {error}
    </p>
  ) : null;
  const feedback = announceError ? <Presence>{errorElement}</Presence> : errorElement;
  return (
    <div className={className} data-validation-path={validationPath}>
      <label htmlFor={id}>{label}</label>
      {children}
      {errorFirst ? feedback : hintElement}
      {errorFirst ? hintElement : feedback}
    </div>
  );
}

export type FieldBinding = ReturnType<typeof useFieldValidity>['control'] & {
  readonly id: string;
  readonly 'aria-invalid': true | undefined;
  readonly 'aria-describedby': string | undefined;
};

export interface FormFieldProps extends Omit<FieldFrameProps, 'id' | 'error' | 'children'> {
  readonly id?: string;
  readonly revision: FieldRevision;
  readonly state: FieldState;
  readonly children: (binding: FieldBinding) => ReactElement;
}

export function FormField({ id, revision, state, children, ...frame }: FormFieldProps) {
  const generatedId = useId();
  const controlId = id ?? generatedId;
  const { message, control } = useFieldValidity(revision, state);
  return (
    <FieldFrame {...frame} id={controlId} error={message}>
      {children({
        ...control,
        id: controlId,
        'aria-invalid': message ? true : undefined,
        'aria-describedby': fieldDescription(
          frame.hint ? `${controlId}-${frame.hintSuffix ?? 'hint'}` : undefined,
          message ? `${controlId}-error` : undefined,
        ),
      })}
    </FieldFrame>
  );
}
