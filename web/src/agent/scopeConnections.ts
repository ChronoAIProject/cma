import { useCallback, useEffect, useMemo, useState } from 'react';
import {
  connectionClient,
  isConnectionReport,
  type ConnectionReport,
  type ConnectionTarget,
} from '../connections/client';
import { useResourceAuthority, useResourceQuery } from '../data/resourceQuery';
import { subscribeToPageFocus } from '../data/pageFocus';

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
  const authority = useResourceAuthority();
  const scope = useMemo(
    () => ({ target, owner, enabled, epoch: authority.epoch }),
    [target, owner, enabled, authority.epoch],
  );
  const [confirmed, setConfirmed] = useState<{ scope: typeof scope; report: ConnectionReport }>();
  const local = confirmed?.scope === scope ? confirmed.report : undefined;
  const authorized =
    enabled &&
    authority.enabled &&
    !!owner &&
    (authority.subject === undefined || authority.subject === owner);
  const { state, reload } = useResourceQuery(connectionClient, {
    key: ['service-connections', agentId, owner ?? null, signature],
    resourceClass: 'operation',
    retryWhen: (error) => error.isRetryable && error.retryAfterMs !== undefined,
    read:
      authorized && !local
        ? async (signal) => {
            const report = await connectionClient.check(target, undefined, signal);
            signal.throwIfAborted();
            if (!isConnectionReport(report))
              throw new Error('Service connections could not be verified.');
            if (report.owner !== owner)
              throw new Error('Your CMA account changed. Open the Agent again.');
            return { value: report };
          }
        : undefined,
  });
  const report = authorized
    ? (local ?? (state.status === 'ready' ? state.value : undefined))
    : undefined;
  const needsConnection = report?.ready === false;
  useEffect(() => {
    if (needsConnection)
      return subscribeToPageFocus((focused) => {
        if (focused) reload();
      });
  }, [needsConnection, reload]);
  const retry = useCallback(() => {
    if (local) setConfirmed(undefined);
    else reload();
  }, [local, reload]);
  return {
    target,
    ready: report?.ready === true,
    checking: enabled && !!owner && report === undefined && state.status === 'loading',
    needsConnection,
    missingServices: report?.services.filter((service) => service.state !== 'satisfied'),
    error: state.status === 'error' ? state.message : undefined,
    retry,
    connected: (report: ConnectionReport) => {
      if (authorized && isConnectionReport(report) && report.owner === owner && report.ready)
        setConfirmed({ scope, report });
    },
  };
}
