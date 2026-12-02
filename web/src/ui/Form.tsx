import { useLayoutEffect, useRef, type ComponentPropsWithoutRef } from 'react';
import { focusElement } from './focus/focusElement';

export interface FormProps extends ComponentPropsWithoutRef<'form'> {
  /** Pass the submit count after validation fails and fields have rendered their errors. */
  readonly invalidSubmit?: number;
}

export function Form({ invalidSubmit, ...props }: FormProps) {
  const element = useRef<HTMLFormElement>(null);

  useLayoutEffect(() => {
    if (!invalidSubmit || !element.current) return;
    const fields = element.current.querySelectorAll<HTMLElement>('[aria-invalid="true"]');
    for (const field of fields) {
      if (field.closest('[aria-hidden="true"], [aria-disabled="true"]')) continue;
      focusElement(field);
      if (field.ownerDocument.activeElement === field) break;
    }
  }, [invalidSubmit]);

  return <form {...props} ref={element} />;
}
