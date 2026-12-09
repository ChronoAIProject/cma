import { useCallback, useLayoutEffect, useRef, useState, type ReactEventHandler } from 'react';

export type FieldRevision = string | number;
export type FieldState =
  | { readonly kind: 'valid' }
  | { readonly kind: 'invalid'; readonly message: string; readonly forRevision: FieldRevision };

export function fieldState(revision: FieldRevision, message?: string): FieldState {
  return message ? { kind: 'invalid', message, forRevision: revision } : { kind: 'valid' };
}

export function fieldDescription(hintId: string, errorId?: string, describedBy?: string): string;
export function fieldDescription(
  hintId?: string,
  errorId?: string,
  describedBy?: string,
): string | undefined;
export function fieldDescription(hintId?: string, errorId?: string, describedBy?: string) {
  return [hintId, errorId, describedBy].filter(Boolean).join(' ') || undefined;
}

type Control = HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement;

export function useFieldValidity(revision: FieldRevision, state: FieldState) {
  const element = useRef<Control>(null);
  const ref = useCallback((control: Control | null) => {
    element.current = control;
  }, []);
  const interacted = useRef(false);
  const [nativeMessage, setNativeMessage] = useState<string>();
  const message =
    state.kind === 'invalid' && Object.is(state.forRevision, revision) ? state.message : undefined;

  const readNativeMessage = (control: Control) => {
    const { validity } = control;
    setNativeMessage(
      control.willValidate && !validity.valid && !validity.customError
        ? control.validationMessage
        : undefined,
    );
  };

  useLayoutEffect(() => {
    const control = element.current;
    if (!control) return;
    // Read constraints after React commits the value, attributes, and any replacement control.
    control.setCustomValidity(message ?? '');
    if (interacted.current) readNativeMessage(control);
  });

  const validate: ReactEventHandler<Control> = (event) => {
    interacted.current = true;
    readNativeMessage(event.currentTarget);
  };

  return {
    message: message ?? nativeMessage,
    control: { ref, onInput: validate, onBlur: validate, onInvalid: validate },
  };
}
