import { AsyncStatus } from '../ui/AsyncStatus';
import { useEffect, useState } from 'react';
import { ApiError } from '@cma/client';
import { useConcurrentCommands } from '../data/command';
import type { ResourceViewsClient } from './client';
import { Button } from '../ui/Button';
import { handoffGeneration } from '../state/verifiedHandoff';
import {
  clearAgentShareToken,
  readAgentShareToken,
  retainAgentShareToken,
} from './agentShareToken';

class ShareHandoffError extends Error {}

export function AgentShareAccept({
  client,
  shareId,
  owner,
  onAccepted,
}: {
  readonly client: ResourceViewsClient;
  readonly shareId: string;
  readonly owner: string;
  readonly onAccepted: (agentId: string) => void;
}) {
  const [token] = useState(() => readAgentShareToken(shareId, owner));
  const [retry, setRetry] = useState(0);
  const [error, setError] = useState<string>();
  const [terminal, setTerminal] = useState(false);
  const startCommand = useConcurrentCommands();
  const generation = handoffGeneration();
  useEffect(() => {
    if (!token) return;
    const request = startCommand(async (signal) => {
      signal.throwIfAborted();
      let retained: string | undefined;
      try {
        retained = retainAgentShareToken(shareId, owner, generation);
      } catch {
        throw new ShareHandoffError('Allow session storage, then reopen the share link.');
      }
      if (retained !== token)
        throw new ShareHandoffError('Open the complete share link supplied by the Agent owner.');
      return client.resourceAccess.redeemAgentShareLink(shareId, token, { signal });
    });
    void request.result
      .then((link) => {
        if (request.signal.aborted) return;
        if (link.id !== shareId || link.revoked_at !== null)
          throw new Error('This share link is no longer available.');
        clearAgentShareToken(shareId, generation);
        onAccepted(link.agent_id);
      })
      .catch((cause: unknown) => {
        if (request.signal.aborted) return;
        if (cause instanceof ShareHandoffError) {
          setTerminal(true);
          setError(cause.message);
          return;
        }
        const refused =
          cause instanceof ApiError && [400, 401, 403, 404, 410, 422].includes(cause.status);
        if (refused) clearAgentShareToken(shareId, generation);
        setTerminal(refused);
        setError(
          refused
            ? 'This link is unavailable, was revoked, or is not shared with your account.'
            : 'The share link could not be accepted. Try again.',
        );
      });
    return request.cancel;
  }, [client, shareId, owner, token, retry, onAccepted, startCommand, generation]);
  return (
    <section className="console__empty" aria-label="Open shared Agent">
      <h1>{error || !token ? 'Shared Agent unavailable' : 'Opening shared Agent'}</h1>
      {error || !token ? (
        <p role="alert">{error ?? 'Open the complete share link supplied by the Agent owner.'}</p>
      ) : (
        <AsyncStatus as="p" live="polite">
          Checking your access…
        </AsyncStatus>
      )}
      {error && !terminal ? (
        <Button
          variant="outline"
          size="sm"
          onClick={() => {
            setError(undefined);
            setRetry((value) => value + 1);
          }}
        >
          Try again
        </Button>
      ) : null}
    </section>
  );
}
