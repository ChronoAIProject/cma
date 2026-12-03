import { hashKey, useQuery, useQueryClient } from '@tanstack/react-query';
import { useCallback, useEffect, useId, useMemo, useSyncExternalStore } from 'react';
import type { TaskExperienceCapabilities } from '@cma/client';
import type { CmaWebClient } from '../api/client';
import { authorityQueryKey } from './authorityQueryKey';
import { resourceScopeId, useResourceAuthority, useResourceQueryClient } from './resourceQuery';
import { subscribeForeground } from './foreground';

const disabled: TaskExperienceCapabilities = {
  task_home_admission: false,
  suggested_followup_admission: false,
  desktop_enable: false,
  browser_takeover: false,
  replay_presentation: false,
};

const online = () => navigator.onLine;
function subscribeOnline(notify: () => void) {
  window.addEventListener('online', notify);
  window.addEventListener('offline', notify);
  return () => {
    window.removeEventListener('online', notify);
    window.removeEventListener('offline', notify);
  };
}

export function useTaskExperience(client: CmaWebClient, accountId?: string) {
  const cacheClient = useQueryClient(useResourceQueryClient());
  const authority = useResourceAuthority();
  const observer = useId();
  const connected = useSyncExternalStore(subscribeOnline, online, online);
  const reader = client.taskExperience;
  const supported = Boolean(
    accountId && reader && (authority.subject === undefined || authority.subject === accountId),
  );
  const enabled = supported && connected && authority.enabled;
  const key = useMemo(
    () =>
      authorityQueryKey(
        accountId,
        authority.epoch,
        authority.session,
        client,
        'task-experience',
        resourceScopeId(reader),
        observer,
      ),
    [accountId, client, reader, authority.epoch, authority.session, observer],
  );
  const hash = hashKey(key);
  const cache = cacheClient.getQueryCache();
  // The key includes opaque identities for the reader and authority signal.
  useQuery(
    {
      queryKey: key,
      enabled,
      queryFn: async ({ signal }) => {
        const request = authority.session ? AbortSignal.any([signal, authority.session]) : signal;
        request.throwIfAborted();
        if (!reader) throw new Error('Task capability reader unavailable.');
        const result = await reader.read({ signal: request });
        request.throwIfAborted();
        return result.account_id === accountId
          ? { capabilities: result.capabilities, confirmed: true }
          : { capabilities: disabled, confirmed: false };
      },
      gcTime: 0,
      retry: false,
      networkMode: 'always',
      refetchOnWindowFocus: false,
      refetchOnReconnect: false,
      notifyOnChangeProps: [],
    },
    cacheClient,
  );
  const subscribe = useCallback(
    (notify: () => void) =>
      cache.subscribe((event) => {
        if (event.query.queryHash === hash && event.type === 'updated') notify();
      }),
    [cache, hash],
  );
  const snapshot = useCallback(
    () => cache.get<{ capabilities: TaskExperienceCapabilities; confirmed: boolean }>(hash)?.state,
    [cache, hash],
  );
  const current = useSyncExternalStore(subscribe, snapshot, snapshot);

  useEffect(() => {
    if (!supported || !authority.enabled) return;
    const refresh = () => {
      if (!online()) return;
      void cacheClient.refetchQueries({ queryKey: key, exact: true });
    };
    const offline = () => cache.get(hash)?.reset();
    const releaseForeground = subscribeForeground(refresh);
    window.addEventListener('online', refresh);
    window.addEventListener('offline', offline);
    return () => {
      releaseForeground();
      window.removeEventListener('online', refresh);
      window.removeEventListener('offline', offline);
    };
  }, [supported, authority.enabled, cacheClient, cache, hash, key]);

  const result = enabled && current?.status !== 'error' ? current?.data : undefined;
  const settled =
    connected &&
    authority.enabled &&
    (!supported || current?.status === 'success' || current?.status === 'error');
  return useMemo(
    () => ({
      ...(result?.capabilities ?? disabled),
      settled,
      confirmed: result?.confirmed === true,
    }),
    [result, settled],
  );
}
