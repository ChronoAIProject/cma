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
import { useAuthenticatedSubject } from '../auth/context';
import { subscribeForeground } from './foreground';
import { useDomainQuery, useReadScope, useReadVisible } from './readScope';

type Reader = Pick<Cma['sandboxStanding'], 'read'>;
type Observation =
  | { readonly kind: 'disabled' }
  | { readonly kind: 'enabled'; readonly standing: SandboxStanding; readonly expires: number };
type Fence = {
  standing?: SandboxStanding;
  fingerprint?: string;
  refusal?: { readonly account: string; readonly revision: string };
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
  const { standing: previous, refusal } = fence;
  if (
    refusal &&
    (refusal.account !== standing.account_ref ||
      BigInt(refusal.revision) > BigInt(standing.standing_revision))
  )
    throw new ProtocolError('Sandbox standing predates the spending refusal');
  if (
    previous &&
    (previous.account_ref !== standing.account_ref ||
      previous.service_id !== standing.service_id ||
      BigInt(previous.standing_revision) > BigInt(standing.standing_revision) ||
      (previous.standing_revision === standing.standing_revision &&
        fence.fingerprint !== fingerprint))
  ) {
    throw new ProtocolError('Sandbox standing changed outside its observation fence');
  }
  fence.refusal = undefined;
  fence.standing = standing;
  fence.fingerprint = fingerprint;
  const remaining = validUntil - (now > observed ? now : observed);
  return { kind: 'enabled', standing, expires: performance.now() + Number(remaining) };
}

export function useSandboxStanding(api: Reader | undefined, active: boolean) {
  const source = api ?? fallback;
  const cache = useQueryClient();
  const subject = useAuthenticatedSubject();
  const scope = useReadScope('usage', source);
  const scopeId = JSON.stringify(scope);
  const visible = useReadVisible(active && api !== undefined && subject !== undefined);
  const scopeToken = useMemo(() => ({ scopeId }), [scopeId]);
  const fences = useRef(new WeakMap<object, Fence>());
  const getFence = useCallback(() => {
    const previous = fences.current.get(scopeToken);
    if (previous) return previous;
    const fence: Fence = {};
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
        const result = await source.read({
          signal,
          minStandingRevision: fence.refusal?.revision ?? fence.standing?.standing_revision,
          timeoutMs: 2000,
        });
        signal.throwIfAborted();
        if (result.enabled) return observe(fence, result.standing, subject);
        fences.current.delete(scopeToken);
        return { kind: 'disabled' };
      } catch (error) {
        // During mixed-version rollout an older server has no standing route.
        if (!fence.standing && !fence.refusal && error instanceof ApiError && error.status === 404)
          return { kind: 'disabled' };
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
      refetchInterval: visible ? pollingMs : false,
    },
  );
  const queryKey = JSON.stringify(read.queryKey);
  const { authority, refetch } = read;
  const recheck = useCallback(async () => {
    if (!visible || !authority.canRead()) return;
    await cache.cancelQueries({ queryKey: JSON.parse(queryKey), exact: true });
    if (!authority.canRead()) return;
    const result = await refetch();
    if (
      authority.canRead() &&
      result.isSuccess &&
      result.data.kind === 'enabled' &&
      performance.now() < result.data.expires
    )
      return result.data.standing;
  }, [authority, cache, queryKey, refetch, visible]);
  const reportRefusal = useCallback(
    (error: unknown) => {
      if (!(error instanceof SandboxFundingError) || !authority.canRead()) return;
      const fence = getFence();
      const { account_ref, standing_revision } = error.funding;
      const known = fence.refusal?.account ?? fence.standing?.account_ref;
      const minimum = fence.refusal?.revision ?? fence.standing?.standing_revision;
      if (
        account_ref &&
        standing_revision &&
        (!known || known === account_ref) &&
        (minimum === undefined || BigInt(standing_revision) >= BigInt(minimum))
      ) {
        fence.refusal = { account: account_ref, revision: standing_revision };
      }
      void recheck();
    },
    [authority, getFence, recheck],
  );
  useEffect(() => {
    if (!visible) return;
    return subscribeForeground(() => {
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
  const unavailable = enabled && !checking && (read.isError || current === expired);
  const standing = visible && !checking && !unavailable ? current?.standing : undefined;
  const previous = visible ? current?.standing : undefined;
  const blocked =
    standing?.funding_state === 'restricted' ||
    (previous !== undefined &&
      (unavailable || (checking && previous.funding_state === 'restricted')));
  return {
    standing,
    enabled,
    hasCurrentLease: enabled && !read.isError && current !== expired,
    checking: visible && checking,
    unavailable,
    previous,
    blocked,
    recheck,
    reportRefusal,
  };
}

export type SandboxFunding = ReturnType<typeof useSandboxStanding>;
export const SandboxFundingContext = createContext<SandboxFunding | undefined>(undefined);

export function useSandboxFunding() {
  return useContext(SandboxFundingContext);
}
