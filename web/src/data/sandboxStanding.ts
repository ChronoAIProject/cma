import {
  createContext,
  useContext,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import { useQueryClient } from '@tanstack/react-query';
import {
  ApiError,
  ProtocolError,
  SandboxFundingError,
  type Cma,
  type SandboxStanding,
} from '@cma/client';
import { useAuthenticatedSubject, useSessionReadSignal } from '../auth/context';
import { takeAgentStartupRead } from './agentStartupReads';
import { subscribeToPageFocus } from './pageFocus';
import { useDomainQuery, useReadScope, useReadVisible } from './readScope';

type Reader = Pick<Cma['sandboxStanding'], 'read'>;
type Observation =
  | { readonly kind: 'disabled' }
  | { readonly kind: 'enabled'; readonly standing: SandboxStanding; readonly expires: number };
type Confirmed = Extract<Observation, { kind: 'enabled' }>;
type Refusal = {
  readonly account: string;
  readonly revision: string;
  readonly reason: SandboxFundingError['funding']['reason_code'];
};
type Fence = {
  confirmed: { readonly observation: Confirmed; readonly fingerprint: string } | undefined;
  refusal: Refusal | undefined;
  failed: boolean;
};

const fallback: Reader = { read: async () => ({ enabled: false }) };
const pollingMs = 5000;

function observe(fence: Fence, standing: SandboxStanding, subject: string): Observation {
  const { observed_at_ms, valid_until_ms, ...decision } = standing;
  const observed = BigInt(observed_at_ms);
  const validUntil = BigInt(valid_until_ms);
  const now = BigInt(Date.now());
  if (
    standing.owner_ref.kind !== 'user' ||
    standing.owner_ref.subject !== subject ||
    observed > now + 5000n ||
    validUntil <= now
  ) {
    throw new ProtocolError('Sandbox standing did not match current owner or lease');
  }
  const fingerprint = JSON.stringify({
    ...decision,
    allowed_actions: [...decision.allowed_actions].sort(),
  });
  const { confirmed, refusal } = fence;
  const previous = confirmed?.observation.standing;
  const revision = BigInt(standing.standing_revision);
  if (
    refusal &&
    (refusal.account !== standing.account_ref ||
      BigInt(refusal.revision) > revision ||
      (BigInt(refusal.revision) === revision &&
        (standing.funding_state !== 'restricted' || standing.reason_code !== refusal.reason)))
  )
    throw new ProtocolError('Sandbox standing predates the spending refusal');
  if (
    previous &&
    (previous.account_ref !== standing.account_ref ||
      previous.service_id !== standing.service_id ||
      BigInt(previous.standing_revision) > BigInt(standing.standing_revision) ||
      (previous.standing_revision === standing.standing_revision &&
        confirmed?.fingerprint !== fingerprint))
  ) {
    throw new ProtocolError('Sandbox standing changed outside its observation fence');
  }
  const remaining = validUntil - (now > observed ? now : observed);
  const observation: Confirmed = {
    kind: 'enabled',
    standing,
    expires: performance.now() + Number(remaining),
  };
  fence.refusal = undefined;
  fence.failed = false;
  fence.confirmed = { observation, fingerprint };
  return observation;
}

export function matchesEligibleStanding(
  expected: SandboxStanding,
  current: SandboxStanding | undefined,
) {
  return (
    expected.funding_state !== 'restricted' &&
    current?.funding_state === expected.funding_state &&
    current.account_ref === expected.account_ref &&
    current.service_id === expected.service_id &&
    current.standing_revision === expected.standing_revision &&
    current.owner_ref.subject === expected.owner_ref.subject &&
    current.owner_ref.issuer === expected.owner_ref.issuer
  );
}

export function useSandboxStanding(api: Reader | undefined, active: boolean) {
  const source = api ?? fallback;
  const cache = useQueryClient();
  const subject = useAuthenticatedSubject();
  const session = useSessionReadSignal();
  const scope = useReadScope('usage', source);
  const scopeId = JSON.stringify(scope);
  const visible = useReadVisible(active && api !== undefined && subject !== undefined);
  const scopeToken = useMemo(() => ({ scopeId }), [scopeId]);
  const fences = useRef(new WeakMap<object, Fence>());
  const [refusalScope, setRefusalScope] = useState<object>();
  const getFence = useCallback(() => {
    const previous = fences.current.get(scopeToken);
    if (previous) return previous;
    const fence: Fence = { confirmed: undefined, refusal: undefined, failed: false };
    fences.current.set(scopeToken, fence);
    return fence;
  }, [scopeToken]);
  const read = useDomainQuery<Observation>(
    'usage',
    source,
    ['sandbox-standing'],
    async (signal) => {
      if (subject === undefined) throw new ProtocolError('Sandbox standing requires an owner');
      const fence = getFence();
      try {
        const minStandingRevision =
          fence.refusal?.revision ?? fence.confirmed?.observation.standing.standing_revision;
        const initial =
          minStandingRevision === undefined
            ? takeAgentStartupRead(session, subject, signal, 'standing')
            : undefined;
        const result = await (initial ??
          source.read({ signal, minStandingRevision, timeoutMs: 2000 }));
        signal.throwIfAborted();
        const observation = result.enabled
          ? observe(fence, result.standing, subject)
          : { kind: 'disabled' as const };
        if (!result.enabled) fences.current.delete(scopeToken);
        setRefusalScope((scope) => (scope === scopeToken ? undefined : scope));
        return observation;
      } catch (error) {
        // During mixed-version rollout an older server has no standing route.
        if (!fence.confirmed && !fence.refusal && error instanceof ApiError && error.status === 404)
          return { kind: 'disabled' };
        if (!signal.aborted && fence.confirmed) fence.failed = true;
        throw error;
      }
    },
    {
      enabled: visible,
      staleTime: 0,
      gcTime: 0,
      retry: false,
      networkMode: 'always',
      refetchOnMount: 'always',
      refetchOnWindowFocus: false,
      refetchInterval: (query) =>
        !visible || (query.state.status === 'success' && query.state.data?.kind === 'disabled')
          ? false
          : pollingMs,
    },
  );
  const queryKey = JSON.stringify(read.queryKey);
  const { authority, refetch } = read;
  const recheck = useCallback(
    async (source?: 'return') => {
      const allowed = () => {
        if (!authority.canRead()) return false;
        if (source !== 'return') return true;
        const { confirmed, failed, refusal } = getFence();
        return (
          confirmed !== undefined &&
          !failed &&
          !refusal &&
          performance.now() < confirmed.observation.expires
        );
      };
      if (!visible || !allowed()) return;
      await cache.cancelQueries({ queryKey: JSON.parse(queryKey), exact: true });
      if (!allowed()) return;
      const result = await refetch();
      if (
        authority.canRead() &&
        result.isSuccess &&
        result.data.kind === 'enabled' &&
        performance.now() < result.data.expires
      )
        return result.data.standing;
    },
    [authority, cache, getFence, queryKey, refetch, visible],
  );
  const canSpend = useCallback(() => {
    if (!authority.canRead()) return false;
    const { confirmed, refusal, failed } = getFence();
    if (refusal) return false;
    if (!confirmed) return true;
    const { observation } = confirmed;
    return (
      !failed &&
      performance.now() < observation.expires &&
      observation.standing.funding_state !== 'restricted'
    );
  }, [authority, getFence]);
  const canFollowReturn = useCallback(
    (expected: SandboxStanding) => {
      if (!canSpend()) return false;
      return matchesEligibleStanding(expected, getFence().confirmed?.observation.standing);
    },
    [canSpend, getFence],
  );
  const reportRefusal = useCallback(
    (error: unknown) => {
      if (!(error instanceof SandboxFundingError) || !authority.canRead()) return;
      const fence = getFence();
      const { account_ref, standing_revision, reason_code } = error.funding;
      const confirmed = fence.confirmed?.observation.standing;
      const known = fence.refusal?.account ?? confirmed?.account_ref;
      const minimum = fence.refusal?.revision ?? confirmed?.standing_revision;
      if (
        error.status === 402 &&
        account_ref &&
        standing_revision &&
        (!known || known === account_ref) &&
        (minimum === undefined || BigInt(standing_revision) >= BigInt(minimum))
      ) {
        fence.refusal = { account: account_ref, revision: standing_revision, reason: reason_code };
        setRefusalScope(scopeToken);
      }
      void recheck();
    },
    [authority, getFence, recheck, scopeToken],
  );
  useEffect(() => {
    if (!visible) return;
    return subscribeToPageFocus((focused) => {
      if (!focused || document.hidden) return;
      void recheck();
    });
  }, [recheck, visible]);

  const [expired, setExpired] = useState<Observation>();
  const current =
    active && authority.ready && read.data?.kind === 'enabled' ? read.data : undefined;
  useEffect(() => {
    if (!current) return;
    const timeout = setTimeout(
      () => setExpired(current),
      Math.max(0, current.expires - performance.now()),
    );
    return () => clearTimeout(timeout);
  }, [current]);

  const checking = read.isFetching || (read.isPending && !read.isError);
  const enabled = visible && current !== undefined;
  const stale = current !== undefined && (read.isError || current === expired);
  const unavailable = enabled && stale;
  const standing = visible && !checking && !unavailable ? current?.standing : undefined;
  const previous = visible ? current?.standing : undefined;
  const refused = refusalScope === scopeToken;
  const blocked = enabled && (stale || refused || previous?.funding_state === 'restricted');
  return {
    standing,
    scope: scopeToken,
    enabled,
    hasCurrentLease: enabled && !stale && !refused,
    checking: visible && checking,
    unavailable,
    previous,
    blocked,
    canSpend,
    canFollowReturn,
    recheck,
    reportRefusal,
  };
}

export type SandboxFunding = ReturnType<typeof useSandboxStanding>;
export const SandboxFundingContext = createContext<SandboxFunding | undefined>(undefined);

export function useSandboxFunding() {
  return useContext(SandboxFundingContext);
}
