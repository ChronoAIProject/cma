import { useEffect, useRef } from 'react';
import type { CommandOptions } from '../../api/client';
import type { DocumentsClient } from '../../api/documents';
import { useQuerySession } from '../queryIdentity';
import { useCommand } from '../command';

/** Keep cancellation and duplicate dispatch tied to the current document view. */
export function useDocumentRequest(client: DocumentsClient, ...scope: (string | undefined)[]) {
  const active = useRef<AbortController | undefined>(undefined);
  const key = JSON.stringify(scope);
  const { epoch, ready, signal, subject } = useQuerySession();
  useEffect(
    () => () => {
      active.current?.abort();
      active.current = undefined;
    },
    [client, epoch, key, ready, signal, subject],
  );
  return {
    begin() {
      if (active.current || !ready || signal?.aborted) return undefined;
      const controller = new AbortController();
      active.current = controller;
      return {
        signal: signal ? AbortSignal.any([signal, controller.signal]) : controller.signal,
        finish() {
          if (active.current === controller) active.current = undefined;
        },
      };
    },
    pending: () => active.current !== undefined,
    cancel: () => active.current?.abort(),
  };
}

export function useDocumentCommand<Value>() {
  const { run } = useCommand<
    {
      send: (options: CommandOptions) => Promise<Value>;
      signal: AbortSignal;
    },
    Value
  >({
    send: ({ send, signal }, context) =>
      send({
        idempotencyKey: context.idempotencyKey,
        signal: AbortSignal.any([signal, context.signal]),
      }),
  });
  return (send: (options: CommandOptions) => Promise<Value>, signal: AbortSignal, key: string) =>
    run({ send, signal }, key);
}
