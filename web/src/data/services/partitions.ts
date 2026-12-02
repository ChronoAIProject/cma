import { isCancelledError, useQueryClient } from '@tanstack/react-query';
import { useId, useLayoutEffect, useMemo, useRef } from 'react';
import { inspectPartition } from '../../services/partitionRecovery';
import { useQuerySession } from '../queryIdentity';
import { gateway } from './profileRevisions';

interface ChannelScope {
  readonly subject: string;
  readonly record: string;
  readonly channel: string;
  readonly version: number;
  readonly consumer?: string;
}

export function usePartitionRead(
  { subject, record, channel, version, consumer: selectedConsumer }: ChannelScope,
  mode: 'comparison' | 'recovery',
  allowed: boolean,
) {
  const client = useQueryClient();
  const instance = useId();
  const session = useQuerySession();
  const enabled =
    allowed && session.ready && (session.subject === undefined || session.subject === subject);
  const authority = useMemo(
    () => ({ subject, enabled, epoch: session.epoch, signal: session.signal }),
    [subject, enabled, session.epoch, session.signal],
  );
  const scope = useMemo(
    () => [
      subject,
      'event-gateway',
      'partition',
      mode,
      session.epoch,
      instance,
      record,
      channel,
      version,
      selectedConsumer ?? null,
    ],
    [subject, mode, session.epoch, instance, record, channel, version, selectedConsumer],
  );
  const current = useRef<{ scope: typeof scope; authority: typeof authority } | undefined>(
    undefined,
  );
  const attempts = useRef(0);
  useLayoutEffect(() => {
    if (!enabled) return;
    current.current = { scope, authority };
    return () => {
      current.current = undefined;
      void client.cancelQueries({ queryKey: scope });
      client.removeQueries({ queryKey: scope });
    };
  }, [client, enabled, scope, authority]);

  async function read(key: string, consumer: string) {
    const lease = current.current;
    if (lease?.scope !== scope || lease.authority !== authority || authority.signal?.aborted)
      return;
    const queryKey = [...scope, key, consumer, ++attempts.current];
    try {
      // The scope already includes the mode and channel. The signal belongs to
      // the current authority and is canceled independently from query keys.
      // eslint-disable-next-line @tanstack/query/exhaustive-deps
      const result = await client.fetchQuery({
        queryKey,
        queryFn: ({ signal }) => {
          const readSignal = authority.signal
            ? AbortSignal.any([signal, authority.signal])
            : signal;
          if (mode === 'recovery') return inspectPartition(channel, key, consumer, readSignal);
          return gateway.inspectChannelPartition(channel, key, {
            consumerId: consumer,
            signal: readSignal,
          });
        },
        gcTime: 0,
        staleTime: 0,
        retry: false,
      });
      if (current.current === lease && !authority.signal?.aborted) return result;
    } catch (error) {
      if (current.current === lease && !authority.signal?.aborted && !isCancelledError(error))
        throw error;
    } finally {
      client.removeQueries({ queryKey, exact: true });
    }
  }
  return { authority, enabled, read };
}
