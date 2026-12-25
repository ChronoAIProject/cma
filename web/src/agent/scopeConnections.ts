import { use, useEffect, useLayoutEffect, useMemo, useRef } from 'react';
import {
  connectionClient,
  isConnectionReport,
  type ConnectionReport,
  type ConnectionTarget,
} from '../connections/client';
import { OtherAccount } from '../connections/otherAccount';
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
  return useServiceConnections(target, owner, enabled);
}

export function useServiceConnections<Target extends ConnectionTarget | undefined>(
  target: Target,
  owner: string | undefined,
  enabled: boolean,
) {
  const otherAccount = use(OtherAccount);
  const authority = useResourceAuthority();
  const authorized =
    enabled &&
    authority.enabled &&
    !!owner &&
    (authority.subject === undefined || authority.subject === owner);
  const scope = useMemo(
    () => ({ target, owner, authorized, epoch: authority.epoch, session: authority.session }),
    [target, owner, authorized, authority.epoch, authority.session],
  );
  const currentScope = useRef<typeof scope>(undefined);
  useLayoutEffect(() => {
    currentScope.current = scope;
    return () => {
      currentScope.current = undefined;
    };
  }, [scope]);
  const { state, reload, withdrawAndReload } = useResourceQuery(connectionClient, {
    key: ['service-connections', owner ?? null, JSON.stringify(target) ?? null],
    resourceClass: 'operation',
    retryWhen: (error) => error.isRetryable && error.retryAfterMs !== undefined,
    read:
      authorized && target
        ? async (signal) => {
            const report = await connectionClient.check(target, undefined, signal);
            signal.throwIfAborted();
            if (!isConnectionReport(report))
              throw new Error('Service connections could not be verified.');
            if (report.owner !== owner) {
              otherAccount?.();
              throw new Error('Your CMA account changed. Open the Agent again.');
            }
            return { value: report };
          }
        : undefined,
  });
  const report = authorized && state.status === 'ready' ? state.value : undefined;
  const needsConnection = report?.ready === false;
  useEffect(() => {
    if (needsConnection)
      return subscribeToPageFocus((focused) => {
        if (focused) reload();
      });
  }, [needsConnection, reload]);
  return {
    target,
    ready: report?.ready === true,
    checking: enabled && !!owner && report === undefined && state.status === 'loading',
    needsConnection,
    missingServices: report?.services.filter((service) => service.state !== 'satisfied'),
    error: state.status === 'error' ? state.message : undefined,
    retry: reload,
    connected: (report: ConnectionReport) => {
      if (
        currentScope.current === scope &&
        authorized &&
        !scope.session?.aborted &&
        isConnectionReport(report) &&
        report.owner === owner &&
        report.ready
      ) {
        withdrawAndReload();
      }
    },
  };
}
