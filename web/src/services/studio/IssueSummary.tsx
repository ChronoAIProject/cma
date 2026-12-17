import { fieldLabel } from './fieldRegistry';
import { recoverFocus } from '../../ui/plate';
import { useId, useLayoutEffect, useRef, type RefObject } from 'react';
import { Button } from '../../ui/Button';
import { revealInvalidField } from './StudioFields';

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

export function IssueSummary({
  issue: { message, path },
  canEdit,
  root,
}: {
  issue: { message: string; path?: string };
  canEdit: boolean;
  root: RefObject<HTMLDivElement | null>;
}) {
  const summary = useRef<HTMLDivElement>(null);
  const id = useId();
  useLayoutEffect(() => {
    const field = canEdit && root.current ? errorField(root.current, path) : undefined;
    if (!field) {
      recoverFocus(summary.current);
      return;
    }
    revealInvalidField(field);
    const previous = field.getAttribute('aria-describedby');
    field.setAttribute('aria-describedby', [previous, id].filter(Boolean).join(' '));
    recoverFocus(field);
    return () => {
      if (previous === null) field.removeAttribute('aria-describedby');
      else field.setAttribute('aria-describedby', previous);
    };
  }, [message, path, canEdit, root, id]);

  return (
    <div role="alert" tabIndex={-1} ref={summary}>
      <p id={id}>
        {path ? `${fieldLabel(path)}: ` : null}
        {message}
      </p>
      {canEdit ? (
        <Button
          variant="outline"
          size="sm"
          onClick={() => {
            const field = root.current && errorField(root.current, path);
            if (field) {
              revealInvalidField(field);
              recoverFocus(field);
              return;
            }
            const invalid = root.current?.querySelector<HTMLElement>(
              'input:invalid, textarea:invalid',
            );
            if (invalid) {
              revealInvalidField(invalid);
              recoverFocus(invalid);
            } else recoverFocus(summary.current);
          }}
        >
          Review channel fields
        </Button>
      ) : null}
    </div>
  );
}
