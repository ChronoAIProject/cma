import { useCallback, useMemo, useState, type RefCallback, type RefObject } from 'react';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';

export interface PreparationDisclosure {
  readonly open: boolean;
  readonly setOpen: (open: boolean) => void;
  readonly detailsRef?: RefCallback<HTMLElement>;
}

export function usePreparationDisclosure(
  scope: object,
  rootRef: RefObject<HTMLElement | null>,
  active = true,
): PreparationDisclosure {
  const [openScope, setOpenScope] = useState<object>();
  const { itemRef } = useFocusRecovery({ rootRef, keys: [scope], active });
  const setOpen = useCallback((open: boolean) => setOpenScope(open ? scope : undefined), [scope]);
  const detailsRef = useMemo(() => itemRef(scope), [itemRef, scope]);
  return { open: openScope === scope, setOpen, detailsRef };
}
