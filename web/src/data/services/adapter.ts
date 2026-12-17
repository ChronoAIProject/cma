import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useContext, useEffect, useId, useLayoutEffect, useMemo, useState } from 'react';
import {
  ServiceError,
  serviceRequest,
  type Service,
  type ServiceSession,
} from '../../services/client';
import { QueryIdentityReady } from '../queryIdentity';
import { serviceKeys } from './keys';

export function isServiceDenial(error: unknown): error is ServiceError {
  return error instanceof ServiceError && (error.status === 401 || error.status === 403);
}

export function useServiceSession(
  service: Service,
  viewer: string | undefined,
  scope: string,
  revision: number,
  halted: boolean,
) {
  const instance = useId();
  const client = useQueryClient();
  const ready = useContext(QueryIdentityReady);
  const queryKey = useMemo(
    () => serviceKeys.session(service, viewer, scope, instance, revision),
    [service, viewer, scope, instance, revision],
  );
  const [committed, setCommitted] = useState(false);
  useEffect(() => {
    // A replayed mount must settle before the first service-session request.
    let current = true;
    queueMicrotask(() => {
      if (current) setCommitted(true);
    });
    return () => {
      current = false;
    };
  }, []);
  const enabled = committed && ready && !halted;
  const { data, error, errorUpdatedAt, isError, refetch } = useQuery({
    queryKey,
    enabled,
    queryFn: ({ signal }) =>
      serviceRequest<ServiceSession>(service, '/auth/session', {
        signal: AbortSignal.any([signal, AbortSignal.timeout(8_000)]),
      }),
    gcTime: 0,
    staleTime: 0,
    retry: false,
    refetchOnWindowFocus: 'always',
    refetchInterval: 45_000,
  });

  useEffect(() => {
    if (!enabled) return;
    const focused = () => {
      if (document.visibilityState === 'visible') void refetch({ cancelRefetch: false });
    };
    window.addEventListener('focus', focused);
    return () => window.removeEventListener('focus', focused);
  }, [enabled, refetch]);

  useLayoutEffect(() => {
    if (halted) void client.cancelQueries({ queryKey, exact: true });
  }, [client, halted, queryKey]);

  return {
    ready,
    data: enabled && !isError ? data : undefined,
    error: enabled ? error : null,
    errorUpdatedAt,
  };
}
