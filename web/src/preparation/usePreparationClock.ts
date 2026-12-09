import { useState } from 'react';
import { useProvisioningClock } from '../create/useProvisioningClock';
import {
  advancePreparationAnchor,
  preparationObservationAnchor,
  type PreparationAnchor,
} from './preparationObservation';
import type { PreparationPresentation } from './preparationPresentation';

const monotonicNow = () => performance.now();

function project(anchor: PreparationAnchor | undefined, sample: number) {
  return anchor && anchor.time + Math.max(0, sample - anchor.sample);
}

export function usePreparationClock(model: PreparationPresentation, visible: boolean) {
  const { observed, end, live } = model.timing;
  const operationId = model.operation?.id;
  const { acceptedAt } = model;
  const sample = useProvisioningClock(live && visible, monotonicNow);
  const evidence = preparationObservationAnchor(model.operation);
  const interrupted = model.stage === 'interrupted';
  const [current, setCurrent] = useState(() => ({
    operationId,
    acceptedAt,
    observed,
    evidence,
    live,
    interrupted,
    interruptedAt: undefined as number | undefined,
    anchor: evidence ?? (observed === undefined ? undefined : { time: observed, sample }),
  }));
  const sameOperation = current.operationId === operationId && current.acceptedAt === acceptedAt;
  if (
    !sameOperation ||
    current.observed !== observed ||
    current.evidence !== evidence ||
    current.live !== live ||
    current.interrupted !== interrupted
  ) {
    const next = evidence ?? (observed === undefined ? undefined : { time: observed, sample });
    setCurrent({
      operationId,
      acceptedAt,
      observed,
      evidence,
      live,
      interrupted,
      interruptedAt:
        interrupted && sameOperation
          ? (current.interruptedAt ?? (current.live ? project(current.anchor, sample) : undefined))
          : undefined,
      anchor: next && advancePreparationAnchor(sameOperation ? current.anchor : undefined, next),
    });
  }
  return {
    now: live ? (project(current.anchor, sample) ?? end) : (current.interruptedAt ?? end),
    frozen: current.interruptedAt !== undefined,
  };
}
