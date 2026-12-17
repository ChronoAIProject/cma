import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { subscriptionService, type ConnectionReport } from '../connections/client';
import { createPreparedConnectionHandoff, readAgentConnections } from '../connections/preparation';
import { connectionReadWait } from '../connections/readCooldown';
import type { useConnectionGate } from '../connections/useConnectionGate';
import { subscribeToPageFocus } from '../data/pageFocus';
import { useQuerySession } from '../data/queryIdentity';
import { isTransientReadCancellation, useTransientRead } from '../data/transientRead';
import type { AgentController } from './controllerTypes';

/** Readiness can overlap loading, but belongs only to this authorized view generation. */
export function useAgentConnectionReadiness(
  agentId: string,
  owner: string | undefined,
  context: object | undefined,
  enabled: boolean,
) {
  const startRead = useTransientRead();
  const { ready: sessionReady, signal: sessionSignal } = useQuerySession();
  const [revision, setRevision] = useState(0);
  const identityScope = useMemo(() => ({ agentId, owner, context }), [agentId, owner, context]);
  const scope = useMemo(
    () => ({ ...identityScope, identityScope, enabled, revision }),
    [identityScope, enabled, revision],
  );
  const readContext = context ?? identityScope;
  const [retryScope, setRetryScope] = useState<typeof scope>();
  const contradicted = useRef<typeof identityScope | undefined>(undefined);
  const [ownerMismatch, setOwnerMismatch] = useState<typeof identityScope>();
  const active = useRef<typeof scope | undefined>(undefined);
  const ownerIdentityCurrent = useCallback(
    () =>
      owner !== undefined &&
      active.current?.identityScope === identityScope &&
      active.current.enabled &&
      contradicted.current !== identityScope,
    [identityScope, owner],
  );
  const prepared = useRef<
    | {
        readonly scope: typeof scope;
        readonly report: ConnectionReport;
        readonly take: () => ConnectionReport | undefined;
      }
    | undefined
  >(undefined);
  const visibilityEpoch = useRef(0);
  const [result, setResult] = useState<{
    readonly scope: typeof scope;
    readonly verified?: ConnectionReport;
    readonly needed?: boolean;
    readonly error?: string;
  }>();
  useLayoutEffect(() => {
    active.current = scope;
    return () => {
      active.current = undefined;
      prepared.current = undefined;
    };
  }, [scope]);
  const discardPrepared = useCallback(() => {
    visibilityEpoch.current += 1;
    prepared.current = undefined;
  }, []);
  useEffect(() => {
    const unsubscribe = subscribeToPageFocus(discardPrepared);
    window.addEventListener('blur', discardPrepared);
    return () => {
      unsubscribe();
      window.removeEventListener('blur', discardPrepared);
    };
  }, [discardPrepared]);
  const accept = useCallback(
    (report: ConnectionReport) => {
      if (!enabled || active.current !== scope) return;
      prepared.current = undefined;
      setRetryScope(undefined);
      if (owner !== undefined && report.owner !== owner) {
        contradicted.current = identityScope;
        setOwnerMismatch(identityScope);
        setResult({
          scope,
          error: 'Your CMA account changed. Open the Agent again to continue.',
        });
        return;
      }
      if (owner !== undefined && report.owner === owner) {
        contradicted.current = undefined;
        setOwnerMismatch(undefined);
      }
      if (report.ready) setResult({ scope, verified: report });
      else if (report.services.some((row) => row.state === 'missing' || row.state === 'inactive'))
        setResult({ scope, needed: true });
      else setResult({ scope, error: 'The connections could not be verified. Please try again.' });
    },
    [enabled, identityScope, owner, scope],
  );
  useEffect(() => {
    if (!enabled || !sessionReady) return;
    let cancelled = false;
    const epoch = visibilityEpoch.current;
    const request = startRead(owner, (signal) =>
      readAgentConnections(readContext, agentId, owner, signal),
    );
    void request.result
      .then((observation) => {
        if (cancelled || sessionSignal?.aborted || active.current !== scope) return;
        const { report } = observation;
        accept(report);
        if (
          observation.prepared &&
          report.ready &&
          owner !== undefined &&
          report.owner === owner &&
          epoch === visibilityEpoch.current &&
          !document.hidden
        )
          prepared.current = { scope, report, take: createPreparedConnectionHandoff(observation) };
      })
      .catch((error: unknown) => {
        if (
          !cancelled &&
          !isTransientReadCancellation(error, sessionSignal) &&
          active.current === scope
        )
          setResult({
            scope,
            error:
              error instanceof Error ? error.message : 'The connections could not be verified.',
          });
      });
    return () => {
      cancelled = true;
      request.cancel();
    };
  }, [accept, agentId, enabled, owner, readContext, scope, startRead, sessionReady, sessionSignal]);
  const current = result?.scope === scope && enabled ? result : undefined;
  const retryScheduled = retryScope === scope && current?.error !== undefined;
  useEffect(() => {
    if (!retryScheduled) return;
    let timer: ReturnType<typeof setTimeout>;
    const checkDeadline = () => {
      if (active.current !== scope) return;
      // Another read in this scope may have extended the shared deadline.
      const wait = connectionReadWait(readContext, owner);
      if (wait > 0) timer = setTimeout(checkDeadline, wait);
      else {
        setRetryScope(undefined);
        setRevision((value) => value + 1);
      }
    };
    timer = setTimeout(checkDeadline, connectionReadWait(readContext, owner));
    return () => clearTimeout(timer);
  }, [owner, readContext, retryScheduled, scope]);
  return {
    scope,
    verified: current?.verified,
    ownerMismatch: ownerMismatch === identityScope,
    ownerIdentityCurrent,
    needed: current?.needed === true,
    error: current?.error,
    retryScheduled,
    accept,
    discardPrepared,
    takePrepared: () => {
      const value = prepared.current;
      prepared.current = undefined;
      if (
        !enabled ||
        document.hidden ||
        active.current !== scope ||
        value?.scope !== scope ||
        value.report !== current?.verified
      )
        return undefined;
      return value.take();
    },
    clearError: () => {
      if (active.current === scope) {
        setRetryScope(undefined);
        setResult((value) => (value?.scope === scope ? { ...value, error: undefined } : value));
      }
    },
    retry: () => {
      if (!enabled || active.current !== scope || retryScheduled) return;
      if (connectionReadWait(readContext, owner) > 0) setRetryScope(scope);
      else setRevision((value) => value + 1);
    },
  };
}

export function reconnectAgentSubscription(
  connections: Pick<ReturnType<typeof useConnectionGate>, 'run'>,
  agentId: string,
  controller: Pick<AgentController, 'clearActionError' | 'reload'>,
) {
  connections.run(
    { type: 'agent', id: agentId },
    () => {
      controller.clearActionError();
      controller.reload();
    },
    true,
  );
}

export function agentConnectionMenu(
  verified: ConnectionReport | undefined,
  connections: Parameters<typeof reconnectAgentSubscription>[0],
  agentId: string,
  controller: Parameters<typeof reconnectAgentSubscription>[2],
) {
  const signInId = 'subscription-sign-in';
  const signInAgain = verified?.services.some(({ service }) => service === subscriptionService);
  return {
    entries: signInAgain
      ? [{ id: signInId, label: 'Sign in to your ChatGPT subscription again' }]
      : [],
    select(id: string) {
      if (id === signInId) reconnectAgentSubscription(connections, agentId, controller);
    },
  };
}
