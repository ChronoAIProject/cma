import { useLayoutEffect, useRef, type ComponentPropsWithoutRef } from 'react';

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
      if (field.matches(':disabled') || field.closest('[hidden], [inert], [aria-hidden="true"]'))
        continue;
      field.focus();
      if (field.ownerDocument.activeElement === field) break;
    }
  }, [invalidSubmit]);

  return <form {...props} ref={element} />;
}
