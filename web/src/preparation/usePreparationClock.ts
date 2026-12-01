import { useState } from 'react';
import { useProvisioningClock } from '../create/useProvisioningClock';
import { preparationObservedAt } from './preparationObservation';
import type { PreparationPresentation } from './preparationPresentation';

const monotonicNow = () => performance.now();

export function usePreparationClock(model: PreparationPresentation, visible: boolean) {
  const { observed, end, live } = model.timing;
  const operationId = model.operation?.id;
  const sample = useProvisioningClock(live && visible, monotonicNow);
  const [anchor, setAnchor] = useState(() => ({
    operationId,
    acceptedAt: model.acceptedAt,
    observed,
    sample: preparationObservedAt(model.operation) ?? sample,
  }));
  // Repeated polls of the same progress must not restart the local increment.
  if (
    anchor.operationId !== operationId ||
    anchor.acceptedAt !== model.acceptedAt ||
    anchor.observed !== observed
  ) {
    setAnchor({
      operationId,
      acceptedAt: model.acceptedAt,
      observed,
      sample: preparationObservedAt(model.operation) ?? sample,
    });
  }
  return live && observed !== undefined ? observed + Math.max(0, sample - anchor.sample) : end;
}
