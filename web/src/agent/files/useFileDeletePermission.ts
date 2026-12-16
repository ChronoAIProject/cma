import { useLayoutEffect, type Dispatch, type RefObject, type SetStateAction } from 'react';

export function useFileDeletePermission<Confirmation extends { readonly kind: string }>(
  canWrite: boolean,
  writeAllowedRef: RefObject<boolean>,
  kind: Confirmation['kind'] | undefined,
  setConfirm: Dispatch<SetStateAction<Confirmation | undefined>>,
) {
  useLayoutEffect(() => {
    writeAllowedRef.current = canWrite;
    if (!canWrite && kind === 'delete')
      queueMicrotask(() => {
        setConfirm((current) => (current?.kind === 'delete' ? undefined : current));
      });
  }, [canWrite, writeAllowedRef, kind, setConfirm]);
}
