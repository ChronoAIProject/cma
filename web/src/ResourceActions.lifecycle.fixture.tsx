import { vi } from 'vitest';
import type { CmaWebClient } from './api/client';
import type { ConnectionReport } from './connections/client';
import { useResourceActions } from './ResourceActions';
import { ToastRegion } from './ui/ToastRegion';

export function Actions({
  client,
  viewerId = 'owner',
  changed = vi.fn(),
}: {
  readonly client: CmaWebClient;
  readonly viewerId?: string;
  readonly changed?: (target: import('./agent/resourceChange').ResourceChange) => void;
}) {
  const actions = useResourceActions(client, changed, undefined, viewerId);
  return (
    <>
      {['first', 'second'].map((id) => (
        <button
          key={id}
          disabled={actions.pending || actions.busySandboxIds.has(id)}
          onClick={() => actions.select({ kind: 'pause_sandbox', sandboxId: id })}
        >
          Pause {id}
        </button>
      ))}
      <button
        disabled={actions.pending || actions.busySandboxIds.has('first')}
        onClick={() => actions.select({ kind: 'revive_sandbox', sandboxId: 'first' })}
      >
        Resume first
      </button>
      {actions.notice}
      <ToastRegion />
      {actions.error === undefined ? null : <p role="alert">{actions.error}</p>}
      {actions.overlay}
    </>
  );
}

export function readyConnections(owner = 'owner'): ConnectionReport {
  return {
    owner,
    ready: true,
    checked_at: '2026-10-15T00:00:00Z',
    services: [],
  };
}
