import { useEffect, useMemo, useRef, useState } from 'react';
import { ApiError, type AgentArtifactMetadata } from '@cma/client';
import type { ResourceViewsClient } from './client';
import { authorizedArtifacts, useAgentArtifacts } from '../data/resourceDetails';
import { useTransientRead } from '../data/transientRead';
import { Button } from '../ui/Button';
import { IconRefreshOutline16 } from '../ui/icons';
import { AsyncStatus } from '../ui/AsyncStatus';
import './AgentArtifacts.css';

export { authorizedArtifacts } from '../data/resourceDetails';

function saveArtifact(bytes: Uint8Array, artifact: AgentArtifactMetadata) {
  const url = URL.createObjectURL(
    new Blob([new Uint8Array(bytes)], { type: 'application/octet-stream' }),
  );
  const anchor = document.createElement('a');
  anchor.href = url;
  anchor.download = artifact.name;
  document.body.append(anchor);
  anchor.click();
  anchor.remove();
  setTimeout(() => URL.revokeObjectURL(url), 0);
}

export function AgentArtifacts({
  client,
  id,
  onAccessChanged,
  enabled = true,
}: {
  readonly client: ResourceViewsClient;
  readonly id: string;
  readonly onAccessChanged?: () => void;
  readonly enabled?: boolean;
}) {
  const [cursors, setCursors] = useState<readonly (string | undefined)[]>([undefined]);
  const cursor = cursors.at(-1);
  const read = useMemo(() => ({ client, id, cursor, enabled }), [client, id, cursor, enabled]);
  const current = useAgentArtifacts(client, id, cursor, enabled, onAccessChanged);
  const startRead = useTransientRead();
  const pending = useRef<{ cancel: () => void } | undefined>(undefined);
  const [download, setDownload] = useState<{ read: typeof read; id: string; message?: string }>();
  useEffect(() => () => pending.current?.cancel(), [read, startRead]);
  useEffect(() => {
    if (current.state.status !== 'ready') pending.current?.cancel();
  }, [current.state.status]);
  const run = async (artifact: AgentArtifactMetadata) => {
    if (!enabled) return;
    pending.current?.cancel();
    let interrupted = false;
    const operation = startRead(undefined, (signal) =>
      authorizedArtifacts(client, id, signal, async () => {
        const bytes = await client.agents.downloadArtifact(id, artifact.id, { signal });
        const hash = await crypto.subtle.digest('SHA-256', new Uint8Array(bytes));
        const digest = [...new Uint8Array(hash)]
          .map((byte) => byte.toString(16).padStart(2, '0'))
          .join('');
        if (bytes.length !== artifact.size_bytes || digest !== artifact.sha256)
          throw new Error('Artifact content did not match its published metadata.');
        return bytes;
      }),
    );
    const request = {
      cancel() {
        interrupted = true;
        operation.cancel();
      },
    };
    pending.current = request;
    setDownload({ read, id: artifact.id });
    const timer = setTimeout(request.cancel, 15_000);
    try {
      const result = await operation.result;
      if (interrupted || pending.current !== request) return;
      saveArtifact(result.value, artifact);
      setDownload(undefined);
    } catch (error) {
      if (!interrupted) {
        setDownload({
          read,
          id: artifact.id,
          message: error instanceof Error ? error.message : 'Artifact download failed.',
        });
        current.reload();
        if (error instanceof ApiError && [401, 403, 404, 409].includes(error.status))
          onAccessChanged?.();
      } else if (pending.current === request) {
        setDownload({
          read,
          id: artifact.id,
          message: 'Artifact download was interrupted. Try again.',
        });
      }
    } finally {
      clearTimeout(timer);
      if (pending.current === request) pending.current = undefined;
    }
  };
  const active = download?.read === read ? download : undefined;
  return (
    <section className="agent-artifacts" aria-label="Approved Agent artifacts">
      <div className="agent-artifacts__header">
        <p>Files explicitly published for this Agent’s readers.</p>
        <Button
          variant="outline"
          size="sm"
          icon={<IconRefreshOutline16 />}
          aria-label="Refresh artifacts"
          disabled={!enabled}
          onClick={current.reload}
        >
          Refresh
        </Button>
      </div>
      {active?.message === undefined ? null : <p role="alert">{active.message}</p>}
      {current.state.status === 'loading' ? (
        <AsyncStatus kind="loading" message="Loading approved artifacts" />
      ) : current.state.status === 'error' ? (
        <AsyncStatus as="p" live="assertive">
          {current.state.message}
        </AsyncStatus>
      ) : (
        <>
          {current.state.value.items.length === 0 ? (
            <AsyncStatus kind="empty" message="No published artifacts on this page." />
          ) : (
            <ul>
              {current.state.value.items.map((artifact) => (
                <li key={artifact.id}>
                  <span>{artifact.name}</span>
                  <span>{artifact.size_bytes.toLocaleString()} bytes</span>
                  <Button
                    variant="outline"
                    size="sm"
                    aria-label={`Download ${artifact.name}`}
                    disabled={active !== undefined && active.message === undefined}
                    onClick={() => void run(artifact)}
                  >
                    Download
                  </Button>
                </li>
              ))}
            </ul>
          )}
          <div className="agent-artifacts__pages">
            <Button
              variant="outline"
              size="sm"
              aria-label="Previous artifacts"
              disabled={cursors.length === 1}
              onClick={() => setCursors((values) => values.slice(0, -1))}
            >
              Previous
            </Button>
            <Button
              variant="outline"
              size="sm"
              aria-label="Next artifacts"
              disabled={current.state.value.next === undefined}
              onClick={() => {
                if (current.state.status === 'ready') {
                  const next = current.state.value.next;
                  if (next !== undefined) setCursors((values) => [...values, next]);
                }
              }}
            >
              Next
            </Button>
          </div>
        </>
      )}
    </section>
  );
}
