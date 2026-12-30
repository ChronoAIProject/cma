import { useEffectEvent, useLayoutEffect, useMemo, useState } from 'react';
import { useCreationClient } from '../../api/context';
import { useAuthenticatedSubject, useSessionReadSignal } from '../../auth/identity';
import type { CreationClient } from '../../create/client';
import { object, validChannelModel } from './model';
import type { useStudioForm } from '../studio/session';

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

export function useChannelDefaultModel(
  enabled: boolean,
  owner: string,
  channelForm: ReturnType<typeof useStudioForm>,
  canAdopt: () => boolean,
  onDirtyAdoption: (draft: ReturnType<typeof object>) => void,
) {
  const { form, draft, isDirty } = channelForm;
  const provider = object(draft.provider);
  const model = object(object(draft.profile).model);
  return useDefaultModel(
    enabled &&
      provider.slug === 'cma_codex' &&
      object(provider.target).type !== 'existing_agent' &&
      model.access === 'managed' &&
      model.model === undefined,
    owner,
    (value) => {
      const current = form.getValues();
      const profile = object(current.draft.profile);
      const currentModel = object(profile.model);
      if (!canAdopt() || currentModel.model !== undefined) return;
      const next = {
        ...current.draft,
        profile: { ...profile, model: { ...currentModel, model: value } },
      };
      if (isDirty) {
        channelForm.edit('draft', next);
        onDirtyAdoption(next);
      } else form.reset({ ...current, draft: next });
    },
  );
}
