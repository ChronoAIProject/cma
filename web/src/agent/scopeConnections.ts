import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import {
  connectionClient,
  isConnectionReport,
  type ConnectionReport,
  type ConnectionTarget,
} from '../connections/client';
import { observeRead } from './transport/readObserver';
import { readRetryDelay } from './transport/readRetry';
import { useResourceAuthority } from '../data/resourceQuery';

/** Complete optional external sign-in before the owner's final scope approval. */
export function useScopeConnections(
  agentId: string,
  owner: string | undefined,
  services: readonly string[],
  enabled: boolean,
) {
  const signature = JSON.stringify([...services].sort());
  const target = useMemo<ConnectionTarget>(
    () => ({
      type: 'agent_service_access',
      id: agentId,
      services: JSON.parse(signature) as string[],
    }),
    [agentId, signature],
  );
  const { subject, epoch, session, enabled: authorized } = useResourceAuthority();
  const active = enabled && authorized && !!owner && (subject === undefined || subject === owner);
  const scope = useMemo(
    () => ({ target, owner, active, epoch, session }),
    [target, owner, active, epoch, session],
  );
  const [result, setResult] = useState<{
    scope: object;
    report?: ConnectionReport;
    error?: string;
  }>();
  const observer = useRef<ReturnType<typeof observeRead> | undefined>(undefined);
  const currentReview = useRef<{ scope: typeof scope } | undefined>(undefined);
  useLayoutEffect(() => {
    currentReview.current = { scope };
    return () => {
      currentReview.current = undefined;
    };
  }, [scope]);
  useEffect(() => {
    if (!scope.active || scope.session?.aborted) return;
    const access = observeRead(
      async (observerSignal) => {
        const signal = scope.session
          ? AbortSignal.any([observerSignal, scope.session])
          : observerSignal;
        const review = currentReview.current;
        if (signal.aborted || review?.scope !== scope) return;
        setResult(undefined);
        try {
          const report = await connectionClient.check(scope.target, undefined, signal);
          if (signal.aborted) return;
          if (currentReview.current !== review) return { cooldown: 0 };
          if (!isConnectionReport(report))
            throw new Error('Service connections could not be verified.');
          if (report.owner !== scope.owner)
            throw new Error('Your CMA account changed. Open the Agent again.');
          setResult({ scope, report });
          return { cooldown: 0 };
        } catch (cause) {
          if (signal.aborted) return;
          if (currentReview.current !== review) return { cooldown: 0 };
          setResult({
            scope,
            error:
              cause instanceof Error ? cause.message : 'Service connections could not be verified.',
          });
          return { cooldown: readRetryDelay(cause, 1), failed: true };
        }
      },
      { immediateForeground: true },
    );
    observer.current = access;
    return () => {
      observer.current = undefined;
      access.dispose();
    };
  }, [scope]);
  const current = result?.scope === scope ? result : undefined;
  return {
    target,
    ready: active && !session?.aborted && current?.report?.ready === true,
    checking: active && current === undefined,
    needsConnection: current?.report?.ready === false,
    missingServices: current?.report?.services.filter((service) => service.state !== 'satisfied'),
    error: current?.error,
    retry: () => observer.current?.refresh(),
    connected: (report: ConnectionReport) => {
      if (
        currentReview.current?.scope === scope &&
        scope.active &&
        !scope.session?.aborted &&
        isConnectionReport(report) &&
        report.owner === scope.owner &&
        report.ready
      ) {
        currentReview.current = { scope };
        setResult(undefined);
        observer.current?.refresh();
      }
    },
  };
}
