import { ApiError, type AgentBrowserClient, type BrowserObservation } from '@cma/client';
import { focusManager, useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useMemo, useRef } from 'react';
import { rateLimitDelay } from '../../agent/transport/readRetry';
import { authorityQueryKey } from '../authorityQueryKey';
import { useQuerySession } from '../queryIdentity';
import { useReadVisible } from '../readScope';
import { resourceScopeId, useResourceQueryClient } from '../resourceQuery';
import { useAgentDetailRequest } from './request';

type Frame = NonNullable<BrowserObservation['frame']>;
type BrowserState = BrowserObservation['state'] | 'forbidden' | 'background_paused';

interface Observation {
  readonly state: BrowserState;
  readonly frame?: Frame;
  readonly location?: string;
  readonly address?: string;
  readonly contextId?: string;
}

interface Observer {
  readonly id: string;
  version: number;
  value?: Observation;
  retryAt: number;
  failures: number;
  terminal: boolean;
}

function resetObserver(observer: Observer) {
  observer.value = undefined;
  observer.terminal = false;
  observer.retryAt = 0;
  observer.failures = 0;
}

function project(value: BrowserObservation, previous: Observation | undefined): Observation {
  const incoming = value.frame;
  const current = previous?.frame;
  const acceptsFrame =
    incoming &&
    Date.parse(incoming.captured_at) <= Date.now() + 1000 &&
    (!current ||
      (incoming.sequence > current.sequence &&
        Date.parse(incoming.captured_at) >= Date.parse(current.captured_at)));
  const dropsFrame = ['unsupported', 'not_enabled', 'paused'].includes(value.state);
  const updateLocation = acceptsFrame || (!incoming && !current);
  return {
    state: value.state,
    frame: dropsFrame ? undefined : acceptsFrame ? incoming : current,
    contextId: value.context_id ?? previous?.contextId,
    location: updateLocation ? value.location : previous?.location,
    address: updateLocation ? value.address : previous?.address,
  };
}

export function useBrowserObservation(
  api: AgentBrowserClient,
  agentId: string,
  incarnation: string,
  active: boolean,
  viewer?: string,
): (Observation & { readonly frameScope: string }) | undefined {
  const client = useQueryClient(useResourceQueryClient());
  const visible = useReadVisible(active);
  const readDetail = useAgentDetailRequest(agentId, viewer);
  const { subject, epoch, signal } = useQuerySession();
  const owner = viewer ?? subject;
  const observer = useMemo<Observer>(
    () => ({
      id: crypto.randomUUID(),
      version: 0,
      retryAt: 0,
      failures: 0,
      terminal: false,
    }),
    // Each authority owns the observer lease and its frame.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [api, agentId, incarnation, readDetail],
  );
  const queryKey = useMemo(
    () =>
      authorityQueryKey(
        owner,
        epoch,
        signal,
        api,
        'browser-observation',
        agentId,
        incarnation,
        resourceScopeId(observer),
      ),
    [owner, epoch, signal, api, agentId, incarnation, observer],
  );
  const queue = useRef(Promise.resolve());
  const query = useQuery(
    // The observer identity covers the authority, request and API lifetime.
    // eslint-disable-next-line @tanstack/query/exhaustive-deps
    {
      queryKey,
      enabled: visible && !observer.terminal,
      queryFn: ({ signal }) => {
        const version = observer.version;
        const operation = queue.current.then(async () => {
          signal.throwIfAborted();
          if (
            !focusManager.isFocused() ||
            version !== observer.version ||
            Date.now() < observer.retryAt
          )
            return { version: -1, value: observer.value };
          try {
            const value = await readDetail(
              'browser-observation',
              AbortSignal.any([signal, AbortSignal.timeout(4000)]),
              (scoped) =>
                api.read(
                  agentId,
                  {
                    runtime_incarnation: incarnation,
                    observer: observer.id,
                    context_id: observer.value?.contextId,
                  },
                  { signal: scoped },
                ),
            );
            signal.throwIfAborted();
            if (version !== observer.version) return { version: -1, value: observer.value };
            const context = observer.value?.contextId;
            observer.failures = 0;
            observer.retryAt = 0;
            if (
              context &&
              value.context_id !== context &&
              !['paused', 'not_enabled', 'unsupported'].includes(value.state)
            ) {
              observer.terminal = true;
              observer.value = { ...observer.value, frame: undefined, state: 'disconnected' };
            } else {
              observer.terminal = ['unsupported', 'not_enabled'].includes(value.state);
              observer.value = project(value, observer.value);
            }
          } catch (error) {
            signal.throwIfAborted();
            if (version !== observer.version) return { version: -1, value: observer.value };
            const failures = ++observer.failures;
            observer.retryAt =
              Date.now() +
              Math.max(1000, rateLimitDelay(error, Math.min(8000, 1000 * 2 ** failures), failures));
            if (error instanceof ApiError && [401, 403, 404, 409].includes(error.status)) {
              observer.terminal = true;
              observer.value = {
                contextId: observer.value?.contextId,
                state: error.status === 409 ? 'disconnected' : 'forbidden',
              };
            } else {
              observer.value = { ...observer.value, state: 'disconnected' };
            }
          }
          return { version, value: observer.value };
        });
        queue.current = operation.then(
          () => undefined,
          () => undefined,
        );
        return operation;
      },
      gcTime: 0,
      networkMode: 'always',
      retry: false,
      refetchInterval: () =>
        observer.terminal ? false : Math.max(1000, observer.retryAt - Date.now()),
      refetchOnWindowFocus: false,
      refetchOnReconnect: false,
      structuralSharing: false,
    },
    client,
  );
  useEffect(() => {
    if (!visible) return;
    return () => {
      ++observer.version;
      // A release follows any read that already entered the observer queue.
      queue.current = queue.current.then(async () => {
        try {
          await api.release(agentId, { runtime_incarnation: incarnation, observer: observer.id });
        } catch {
          // If the release cannot be confirmed, the server expires the lease.
        }
      });
    };
  }, [agentId, api, incarnation, observer, visible]);
  useEffect(() => {
    if (!active) {
      resetObserver(observer);
      client.setQueryData(queryKey, { version: -1, value: undefined });
    }
  }, [active, client, observer, queryKey]);
  if (!active) return undefined;
  const frameScope = `${observer.id}:${observer.version}`;
  if (!visible) {
    return {
      ...query.data?.value,
      state: 'background_paused',
      frame: undefined,
      frameScope,
    };
  }
  const value = query.data?.value;
  if (!value) return undefined;
  // A frame from before the tab hid cannot restore input until a new read confirms it.
  if (query.data?.version !== observer.version && !observer.terminal)
    return { ...value, state: 'loading', frameScope };
  return { ...value, frameScope };
}
