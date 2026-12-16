import {
  effectiveAccess,
  enumeration,
  object,
  optional,
  raceWithAbortSignal,
  text,
  type EffectiveAccess,
} from '@cma/client';
import { focusManager, onlineManager } from '@tanstack/react-query';
import { beginReadLifetime } from './authorizedObservation';
import type { AuthorizedValue } from './authorizedTypes';
import { restoreResourcePoint } from './resourceRecheck';
import type { resourceRefusals } from './resourceRefusal';

type Scope = ReturnType<typeof resourceRefusals>;
type Evidence = NonNullable<ReturnType<Scope['current']>>;
type Leg = 'detail' | 'access';

interface PairedPublication {
  readonly generation: number;
  readonly revalidateAt: string;
}

interface AgentPointGrant {
  readonly evidence: Evidence;
  readonly signal: AbortSignal;
  readonly publish: (
    result: AuthorizedValue<unknown>,
    signal: AbortSignal,
  ) => Promise<PairedPublication>;
}

export const agentPointGrants = new WeakMap<Promise<unknown>, AgentPointGrant>();

export interface AgentPointReader {
  readonly scope: Scope;
  readonly id: string;
  readonly leg: Leg;
  readonly prepare: () => ((grant: AgentPointGrant) => Promise<unknown> | undefined) | undefined;
}

const detailProof = object({ id: text, access: optional(enumeration('shared')) });
const inactive = () => new DOMException('Agent access check ended.', 'AbortError');

export function beginAgentPointRetry(
  detail: AgentPointReader,
  access: AgentPointReader,
  lifetime: AbortSignal | undefined,
  authority: () => boolean,
) {
  if (
    detail.scope !== access.scope ||
    detail.id !== access.id ||
    detail.leg !== 'detail' ||
    access.leg !== 'access'
  )
    return;
  const scope = detail.scope;
  const point = ['agent', detail.id] as const;
  const evidence = scope.current(point);
  const active = () =>
    !lifetime?.aborted &&
    focusManager.isFocused() &&
    onlineManager.isOnline() &&
    !document.hidden &&
    authority();
  if (!evidence?.withdrawn || !active()) return;
  const startDetail = detail.prepare();
  const startAccess = access.prepare();
  if (!startDetail || !startAccess) return;
  const attempt = scope.beginRead();
  const { signal, cancel } = beginReadLifetime(lifetime);
  const deadline = Date.now() + 55_000;
  let detailResult: { shared: boolean; deadline: number; signal: AbortSignal } | undefined;
  let accessResult: { value: EffectiveAccess; deadline: number; signal: AbortSignal } | undefined;
  let committed = false;
  let complete!: (proof: PairedPublication) => void;
  const completed = new Promise<PairedPublication>((resolve) => {
    complete = resolve;
  });
  const commit = () => {
    if (!detailResult || !accessResult) return;
    const { owner, shared_by } = accessResult.value;
    if (!detailResult.shared && (shared_by || owner?.kind !== 'person' || !owner.is_current_person))
      throw new Error('Agent access changed. Check access again.');
    const expires = Math.min(detailResult.deadline, accessResult.deadline);
    const revalidateAt = new Date(expires).toISOString();
    if (
      !active() ||
      signal.aborted ||
      detailResult.signal.aborted ||
      accessResult.signal.aborted ||
      expires <= Date.now()
    )
      throw inactive();
    const generation = restoreResourcePoint(scope, point, evidence, attempt, revalidateAt);
    if (generation === undefined) throw inactive();
    committed = true;
    complete({ generation, revalidateAt });
  };
  const grant = (leg: Leg): AgentPointGrant => ({
    evidence,
    signal,
    publish: async (result, request) => {
      const expires =
        result.revalidateAt == null
          ? deadline
          : Math.min(deadline, Date.parse(result.revalidateAt));
      if (!Number.isFinite(expires) || expires <= Date.now())
        throw new Error('Agent access proof has expired.');
      if (!active() || signal.aborted || request.aborted || scope.current(point) !== evidence)
        throw inactive();
      if (leg === 'detail') {
        const value = detailProof(result.value);
        if (value.id !== detail.id) throw new Error('Agent access identity changed.');
        detailResult = { shared: value.access === 'shared', deadline: expires, signal: request };
      } else {
        const value = effectiveAccess(result.value);
        accessResult = { value, deadline: expires, signal: request };
      }
      commit();
      return raceWithAbortSignal(AbortSignal.any([signal, request]), () => completed);
    },
  });

  const detailFetch = startDetail(grant('detail'));
  const accessFetch = startAccess(grant('access'));
  if (!detailFetch || !accessFetch) cancel();
  const stop = () => {
    if (!committed) cancel();
  };
  if (detailFetch) void detailFetch.then(stop, stop);
  if (accessFetch) void accessFetch.then(stop, stop);
  return { cancel, settled: Promise.allSettled([detailFetch, accessFetch]) };
}
