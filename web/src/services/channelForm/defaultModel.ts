import { useEffectEvent, useLayoutEffect, useMemo, useState } from 'react';
import { useCreationClient } from '../../api/context';
import { useAuthenticatedSubject, useSessionReadSignal } from '../../auth/context';
import type { CreationClient } from '../../create/client';
import { validChannelModel } from './model';

export async function readDefaultModel(client: CreationClient, signal: AbortSignal) {
  signal.throwIfAborted();
  const { items, next } = await client.listProfiles('agent', 'default', { signal });
  signal.throwIfAborted();
  const [choice] = items;
  if (
    items.length !== 1 ||
    next !== undefined ||
    choice?.source !== 'default' ||
    typeof choice.id !== 'string' ||
    !choice.id.trim() ||
    !Number.isSafeInteger(choice.revision) ||
    choice.revision < 1
  )
    throw new Error('Invalid deployment default reference.');
  const resolved = await client.readProfile('agent', choice, { signal });
  signal.throwIfAborted();
  const { revision } = resolved;
  if (
    resolved.kind !== 'agent' ||
    revision.profileId !== choice.id ||
    revision.revision !== choice.revision ||
    typeof revision.digest !== 'string' ||
    !revision.digest.trim() ||
    (choice.digest !== undefined && choice.digest !== revision.digest) ||
    !revision.content ||
    typeof revision.content !== 'object' ||
    Array.isArray(revision.content)
  )
    throw new Error('Invalid deployment default revision.');
  const model = resolved.revision.content.model;
  if (model !== undefined && !validChannelModel(model))
    throw new Error('Invalid deployment default model.');
  return {
    model,
    reference: { id: choice.id, revision: choice.revision, digest: revision.digest },
  };
}

export function useDefaultModel(enabled: boolean, owner: string, adopt: (model: string) => void) {
  const client = useCreationClient();
  const viewer = useAuthenticatedSubject();
  const session = useSessionReadSignal();
  const [revision, setRevision] = useState(0);
  const request = useMemo(
    () => ({ client, session, enabled, owner, viewer, revision }),
    [client, session, enabled, owner, viewer, revision],
  );
  const [settled, setSettled] = useState<{
    request: typeof request;
    status: 'missing' | 'unavailable';
  }>();
  const apply = useEffectEvent(adopt);
  useLayoutEffect(() => {
    if (!request.enabled || !request.client) return;
    const controller = new AbortController();
    const signal = request.session
      ? AbortSignal.any([controller.signal, request.session])
      : controller.signal;
    void readDefaultModel(request.client, signal).then(
      ({ model }) => {
        if (signal.aborted) return;
        if (model === undefined) setSettled({ request, status: 'missing' });
        else apply(model);
      },
      () => {
        if (!signal.aborted) setSettled({ request, status: 'unavailable' });
      },
    );
    return () => controller.abort();
  }, [request]);
  return {
    status: !enabled
      ? 'idle'
      : !client || session?.aborted
        ? 'unavailable'
        : settled?.request === request
          ? settled.status
          : 'loading',
    retry: () => setRevision((value) => value + 1),
  };
}
