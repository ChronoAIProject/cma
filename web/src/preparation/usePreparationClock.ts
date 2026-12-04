import { useState } from 'react';
import { useProvisioningClock } from '../create/useProvisioningClock';
import { advancePreparationAnchor, preparationObservationAnchor } from './preparationObservation';
import type { PreparationPresentation } from './preparationPresentation';

const monotonicNow = () => performance.now();

export function usePreparationClock(model: PreparationPresentation, visible: boolean) {
  const { observed, end, live } = model.timing;
  const operationId = model.operation?.id;
  const { acceptedAt } = model;
  const sample = useProvisioningClock(live && visible, monotonicNow);
  const evidence = preparationObservationAnchor(model.operation);
  const [current, setCurrent] = useState(() => ({
    operationId,
    acceptedAt,
    observed,
    evidence,
    anchor: evidence ?? (observed === undefined ? undefined : { time: observed, sample }),
  }));
  const sameOperation = current.operationId === operationId && current.acceptedAt === acceptedAt;
  if (!sameOperation || current.observed !== observed || current.evidence !== evidence) {
    const next = evidence ?? (observed === undefined ? undefined : { time: observed, sample });
    setCurrent({
      operationId,
      acceptedAt,
      observed,
      evidence,
      anchor: next && advancePreparationAnchor(sameOperation ? current.anchor : undefined, next),
    });
  }
  const { anchor } = current;
  return live && anchor ? anchor.time + Math.max(0, sample - anchor.sample) : end;
}
