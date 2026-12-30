import { AsyncStatus } from '../ui/AsyncStatus';
import { useEffect, useRef, useState } from 'react';
import { ApiError, ValidationError, type PublishAgentArtifactRequest } from '@cma/client';
import type { ResourceViewsClient } from './client';
import { Button } from '../ui/Button';
import { ActionButton } from '../ui/actions/ActionButton';
import { useAsyncAction } from '../ui/actions/useAsyncAction';
import type { ActionOutcome } from '../ui/actions/types';
import { useSessionMutation } from '../data/command';
import { resourceScopeId, useResourceAuthority } from '../data/resourceQuery';

const supported = [
  'text/plain',
  'text/markdown',
  'application/json',
  'application/pdf',
  'application/octet-stream',
  'image/png',
  'image/jpeg',
  'image/webp',
];
type RetainedPublication = { body: PublishAgentArtifactRequest; key: string };
export class ArtifactPublicationRecovery {
  #pending: RetainedPublication | undefined;
  get pending() {
    return this.#pending;
  }
  retain(value: RetainedPublication | undefined) {
    this.#pending = value;
  }
}
interface Props {
  readonly enabled?: boolean;
  readonly client: ResourceViewsClient;
  readonly id: string;
  readonly onPublished: () => void;
  readonly onAccessChanged: () => void;
  readonly recovery?: ArtifactPublicationRecovery;
}
export function PublishArtifact(props: Props) {
  const [scope, setScope] = useState({
    client: props.client,
    id: props.id,
    recovery: props.recovery,
    revision: 0,
  });
  if (scope.client !== props.client || scope.id !== props.id || scope.recovery !== props.recovery)
    setScope({
      client: props.client,
      id: props.id,
      recovery: props.recovery,
      revision: scope.revision + 1,
    });
  return <PublicationForm key={scope.revision} {...props} />;
}
function PublicationForm({
  client,
  id,
  onPublished,
  onAccessChanged,
  recovery,
  enabled = true,
}: Props) {
  const [file, setFile] = useState<File>();
  const [confirmed, setConfirmed] = useState(recovery?.pending !== undefined);
  const [retrying, setRetrying] = useState(recovery?.pending !== undefined);
  const [message, setMessage] = useState<string>();
  const request = useRef<symbol | undefined>(undefined);
  const retained = useRef<{ body: PublishAgentArtifactRequest; key: string } | undefined>(
    recovery?.pending,
  );
  const authority = useResourceAuthority();
  useEffect(
    () => () => {
      request.current = undefined;
    },
    [client, id, authority.subject, authority.epoch, authority.session, authority.enabled],
  );
  const command = useSessionMutation({
    send: async (body: PublishAgentArtifactRequest, { signal, idempotencyKey }) => {
      const current = await client.resourceAccess.effective('agent', id, { signal });
      signal.throwIfAborted();
      if (!current.capabilities.includes('manage_sharing')) {
        onAccessChanged();
        throw new Error('Current access does not allow publishing artifacts.');
      }
      return client.agents.publishArtifact(id, body, { idempotencyKey, signal });
    },
    invalidate: [
      {
        predicate: ({ queryKey }) =>
          queryKey[0] === authority.subject &&
          queryKey[2] === authority.epoch &&
          queryKey[3] === 'resources' &&
          queryKey[4] === resourceScopeId(client) &&
          queryKey[5] === resourceScopeId(authority.session) &&
          queryKey[7] === 'artifacts' &&
          queryKey[8] === id,
      },
    ],
  });
  const run = async (): Promise<ActionOutcome> => {
    if (
      !enabled ||
      !confirmed ||
      (file === undefined && retained.current === undefined) ||
      request.current !== undefined
    )
      return { kind: 'rejected', message: 'Artifact publication is unavailable.' };
    const pending = Symbol();
    request.current = pending;
    setMessage(undefined);
    try {
      if (retained.current === undefined) {
        if (file === undefined || file.size === 0 || file.size > 1024 * 1024)
          throw new Error('Choose a file between 1 byte and 1 MiB.');
        const media = file.type || 'application/octet-stream';
        if (!supported.includes(media))
          throw new Error('This file type is not supported for publication.');
        const bytes = new Uint8Array(await file.arrayBuffer());
        if (request.current !== pending)
          return { kind: 'unknown', message: 'Publication could not be confirmed.' };
        let binary = '';
        for (let offset = 0; offset < bytes.length; offset += 8192)
          binary += String.fromCharCode(...bytes.subarray(offset, offset + 8192));
        retained.current = {
          body: {
            name: file.name,
            media_type: media as PublishAgentArtifactRequest['media_type'],
            content_base64: btoa(binary),
          },
          key: crypto.randomUUID(),
        };
        setRetrying(true);
        recovery?.retain(retained.current);
      }
      await command.run(retained.current.body, retained.current.key);
      if (request.current !== pending)
        return { kind: 'unknown', message: 'Publication could not be confirmed.' };
      retained.current = undefined;
      recovery?.retain(undefined);
      setRetrying(false);
      setFile(undefined);
      setConfirmed(false);
      setMessage('Artifact published.');
      onPublished();
      return { kind: 'succeeded', message: 'Artifact published.' };
    } catch (error) {
      if (request.current === pending) {
        const rejected =
          error instanceof ValidationError ||
          (error instanceof ApiError &&
            error.status === 400 &&
            error.code === 'invalid_artifact_request');
        if (rejected) {
          retained.current = undefined;
          recovery?.retain(undefined);
          setRetrying(false);
        }
        const detail =
          error instanceof Error
            ? error.message
            : 'Publication could not be confirmed. Retry to check the same request.';
        setMessage(detail);
        if (error instanceof ApiError && [401, 403, 404, 409].includes(error.status))
          onAccessChanged();
        return {
          kind: rejected || retained.current === undefined ? 'rejected' : 'unknown',
          message: detail,
        };
      }
      return { kind: 'unknown', message: 'Publication could not be confirmed.' };
    } finally {
      if (request.current === pending) request.current = undefined;
    }
  };
  const available = enabled && authority.enabled && confirmed && (file !== undefined || retrying);
  const action = useAsyncAction({
    availability: available ? { allowed: true } : { allowed: false, reasonId: '' },
    pendingLabel: 'Publishing artifact',
    unknownMessage: 'Publication could not be confirmed. Retry to check the same request.',
    reportUnexpectedError: () => console.warn('Unexpected artifact publication failure.'),
    execute: run,
    reconcile: run,
  });
  const busy = action.busy || command.isPending;
  const label = busy
    ? 'Publishing artifact'
    : retrying
      ? 'Retry artifact publication'
      : 'Publish artifact';

  return (
    <div className="agent-artifacts">
      <p>
        Publish a selected file for this Agent’s current and future readers. Published content is
        retained with the Agent. Previously downloaded copies cannot be recalled.
      </p>
      <label className="agent-artifacts__file">
        Artifact file
        <input
          type="file"
          disabled={busy || retrying}
          onChange={(event) => {
            setFile(event.target.files?.[0]);
            setConfirmed(false);
            setMessage(undefined);
          }}
        />
      </label>
      <label className="agent-artifacts__approval">
        <input
          type="checkbox"
          checked={confirmed}
          disabled={busy}
          onChange={(event) => setConfirmed(event.target.checked)}
        />
        <span>I approve sharing this file with everyone who can read this Agent.</span>
      </label>
      {available || busy ? (
        <ActionButton
          variant="primary"
          action={action}
          operation={
            action.state.phase === 'settled' && action.state.outcome.kind === 'unknown'
              ? 'reconcile'
              : 'execute'
          }
        >
          {label}
        </ActionButton>
      ) : (
        <Button variant="primary" disabled>
          {label}
        </Button>
      )}
      {message === undefined ? null : (
        <AsyncStatus as="p" live="polite">
          {message}
        </AsyncStatus>
      )}
    </div>
  );
}
