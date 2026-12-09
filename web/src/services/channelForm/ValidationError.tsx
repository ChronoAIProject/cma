import { fieldError } from '../studio/fieldRegistry';
import { useId, useLayoutEffect, useRef, type RefObject } from 'react';
import { Button } from '../../ui/Button';
import { revealInvalidField } from '../studio/StudioFields';

const editable =
  'input:not(:disabled):not([readonly]), textarea:not(:disabled):not([readonly]), button:not(:disabled)';

export function errorField(root: HTMLElement, pointer: string | undefined) {
  if (!pointer) return undefined;
  const candidates = [...root.querySelectorAll<HTMLElement>('[data-validation-path]')]
    .filter((element) => {
      const path = element.dataset.validationPath!;
      return pointer === path || pointer.startsWith(`${path}/`);
    })
    .sort((a, b) => b.dataset.validationPath!.length - a.dataset.validationPath!.length);
  for (const element of candidates) {
    const control = element.querySelector<HTMLElement>(editable);
    if (control) return control;
  }
}

export function ValidationError({
  error,
  canEdit,
  root,
}: {
  error: string;
  canEdit: boolean;
  root: RefObject<HTMLDivElement | null>;
}) {
  const summary = useRef<HTMLDivElement>(null);
  const id = useId();
  const parsed = fieldError(error);
  useLayoutEffect(() => {
    const field = canEdit && root.current ? errorField(root.current, parsed.path) : undefined;
    if (!field) {
      summary.current?.focus();
      return;
    }
    revealInvalidField(field);
    const previous = field.getAttribute('aria-describedby');
    field.setAttribute('aria-describedby', [previous, id].filter(Boolean).join(' '));
    field.focus();
    return () => {
      if (previous === null) field.removeAttribute('aria-describedby');
      else field.setAttribute('aria-describedby', previous);
    };
  }, [error, parsed.path, canEdit, root, id]);

  return (
    <div role="alert" tabIndex={-1} ref={summary}>
      <p id={id}>
        {parsed.label ? `${parsed.label}: ` : null}
        {parsed.message}
      </p>
      {canEdit ? (
        <Button
          onClick={() => {
            const field = root.current && errorField(root.current, parsed.path);
            if (field) {
              revealInvalidField(field);
              field.focus();
              return;
            }
            const invalid = root.current?.querySelector<HTMLElement>(
              'input:invalid, textarea:invalid',
            );
            if (invalid) {
              revealInvalidField(invalid);
              invalid.focus();
            } else summary.current?.focus();
          }}
        >
          Review channel fields
        </Button>
      ) : null}
    </div>
  );
}
