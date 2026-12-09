import { ApiError } from '@cma/client';
import { useEffectEvent, useLayoutEffect, useState } from 'react';
import { useSessionReadSignal } from '../../auth/context';
import { Button } from '../../ui/Button';
import { ServiceError, type Denied } from '../client';

type Read<T> =
  | { status: 'idle' | 'loading' }
  | { status: 'denied' | 'failed'; code?: number }
  | { status: 'ready'; value: T };

export function useStudioRead<T>(
  active: boolean,
  load: (signal: AbortSignal) => Promise<T>,
  denied: Denied,
  reuse = false,
) {
  const authority = useSessionReadSignal();
  const reportDenial = useEffectEvent(denied);
  const [revision, setRevision] = useState(0);
  const [result, setResult] = useState<{
    load: typeof load;
    revision: number;
    authority: typeof authority;
    read: Read<T>;
  }>();
  const completed =
    result?.load === load && result.revision === revision && result.authority === authority;
  const cached = completed && reuse;
  useLayoutEffect(() => {
    if (!active || cached || authority?.aborted) return;
    const request = new AbortController();
    const signals = [request.signal, AbortSignal.timeout(15000)];
    if (authority) signals.push(authority);
    const signal = AbortSignal.any(signals);
    void load(signal).then(
      (value) => {
        if (!signal.aborted)
          setResult({ load, revision, authority, read: { status: 'ready', value } });
      },
      (error: unknown) => {
        if (request.signal.aborted || authority?.aborted) return;
        const code =
          error instanceof ServiceError || error instanceof ApiError ? error.status : undefined;
        const forbidden = code === 401 || code === 403;
        if (forbidden) reportDenial(code);
        setResult({
          load,
          revision,
          authority,
          read: { status: forbidden ? 'denied' : 'failed', code },
        });
      },
    );
    return () => request.abort();
  }, [active, cached, authority, load, revision]);
  const read: Read<T> = !active
    ? { status: 'idle' }
    : completed
      ? result.read
      : { status: 'loading' };
  return { read, retry: () => setRevision((current) => current + 1) };
}

export function DiscoveryStatus({
  status,
  resource,
  retry,
}: {
  status: Read<unknown>['status'];
  resource: string;
  retry: () => void;
}) {
  if (status === 'loading') return <p role="status">Loading {resource}…</p>;
  if (status === 'denied') return <p role="status">You don’t have access to {resource}.</p>;
  if (status === 'failed')
    return (
      <p role="status">
        Couldn’t load {resource}. <Button onClick={retry}>Retry</Button>
      </p>
    );
}
