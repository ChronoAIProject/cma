import { isCancelledError, useQueryClient } from '@tanstack/react-query';
import { useCallback, useId, useRef } from 'react';
import { authorityQueryKey } from './authorityQueryKey';
import { useResourceAuthority, useResourceQueryClient } from './resourceQuery';

export function isTransientReadCancellation(error: unknown, session?: AbortSignal): boolean {
  return session?.aborted === true || isCancelledError(error);
}

/** An imperative read has one owner and one lifetime, even for repeated requests. */
export function useTransientRead() {
  const client = useQueryClient(useResourceQueryClient());
  const { enabled, epoch, session, subject } = useResourceAuthority();
  const observer = useId();
  const serial = useRef(0);

  return useCallback(
    function start<Value>(
      owner: string | undefined,
      read: (signal: AbortSignal) => Promise<Value>,
    ) {
      const queryKey = authorityQueryKey(
        subject ?? owner,
        epoch,
        session,
        read,
        'transient-read',
        enabled,
        observer,
        ++serial.current,
      );
      const forget = () => client.removeQueries({ queryKey, exact: true });
      let response: { value: Value } | undefined;
      const result = client
        .fetchQuery({
          queryKey,
          queryFn: async ({ signal }) => {
            const request = session ? AbortSignal.any([session, signal]) : signal;
            if (!enabled || (subject && owner && subject !== owner))
              throw new DOMException('Read authority changed.', 'AbortError');
            request.throwIfAborted();
            const value = await read(request);
            request.throwIfAborted();
            response = { value };
            // The caller owns the result, which may be a protected resource.
            return true;
          },
          networkMode: 'always',
          retry: false,
          gcTime: Infinity,
        })
        .then(() => {
          session?.throwIfAborted();
          if (!response) throw new Error('Transient read completed without a result.');
          return response.value;
        })
        .finally(forget);
      return { result, cancel: forget };
    },
    [client, enabled, epoch, observer, session, subject],
  );
}
