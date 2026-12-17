import { AsyncStatus } from '../ui/AsyncStatus';
import { useLayoutEffect, useMemo, useRef, useState } from 'react';
import {
  ApiError,
  type AgentProvenanceInventoryItem,
  type AgentProvenanceInventoryOptions,
} from '@cma/client';
import type { ResourceViewsClient } from './client';
import { Button } from '../ui/Button';
import styles from './AgentInventory.module.css';
import { useTransientRead } from '../data/transientRead';
import { readIsDenied } from '../data/readPolicy';
import { saveAgentDownload } from '../agent/saveDelivery';

export function inventoryExport(rows: readonly AgentProvenanceInventoryItem[]): string {
  return (
    JSON.stringify(
      {
        agents: rows.map((row) => ({
          agent_id: row.agent_id,
          title: row.title,
          status: row.status,
          created_at: row.created_at,
          updated_at: row.updated_at,
          creation_origin: row.creation_origin,
          ...(row.channel_usage === undefined
            ? {}
            : {
                channel_usage: {
                  active: row.channel_usage.active,
                  has_history: row.channel_usage.has_history,
                  first_used_at: row.channel_usage.first_used_at,
                  last_used_at: row.channel_usage.last_used_at,
                },
              }),
        })),
      },
      null,
      2,
    ) + '\n'
  );
}

export function ExportInventoryPage({
  client,
  options,
  disabled,
  onAccessChanged,
}: {
  readonly client: ResourceViewsClient;
  readonly options: AgentProvenanceInventoryOptions;
  readonly disabled: boolean;
  readonly onAccessChanged?: (refused: boolean) => void;
}) {
  const startRead = useTransientRead();
  const context = useMemo(() => ({ client, options, startRead }), [client, options, startRead]);
  const pending = useRef<() => void>(undefined);
  const [state, setState] = useState<{
    readonly context: typeof context;
    readonly status: 'loading' | 'error' | 'done';
    readonly message?: string;
  }>();
  useLayoutEffect(
    () => () => {
      pending.current?.();
      pending.current = undefined;
    },
    [context],
  );
  const status = state?.context === context ? state : undefined;
  const run = async () => {
    pending.current?.();
    // Re-read this page under current authorization before creating the file.
    const operation = context.startRead(undefined, (signal) =>
      context.client.agents.provenanceInventory({ ...context.options, signal }),
    );
    pending.current = operation.cancel;
    setState({ context, status: 'loading' });
    const timer = setTimeout(operation.cancel, 15_000);
    try {
      const page = await operation.result;
      if (operation.cancelled || pending.current !== operation.cancel) return;
      saveAgentDownload(
        new Blob([inventoryExport(page.items)], { type: 'application/json' }),
        'cma-agents-page.json',
      );
      setState({ context, status: 'done' });
    } catch (error) {
      if (pending.current === operation.cancel) {
        setState({
          context,
          status: 'error',
          message:
            error instanceof Error && !operation.cancelled
              ? error.message
              : 'The export could not check current access. Try again.',
        });
        if (!operation.cancelled)
          onAccessChanged?.(error instanceof ApiError && readIsDenied(error.status));
      }
    } finally {
      clearTimeout(timer);
      if (pending.current === operation.cancel) pending.current = undefined;
    }
  };
  return (
    <div className={styles.export}>
      <Button
        variant="outline"
        size="responsive"
        disabled={disabled || status?.status === 'loading'}
        onClick={() => void run()}
      >
        Export this page
      </Button>
      {status?.status === 'loading' ? (
        <AsyncStatus as="span" live="polite">
          Checking access for export
        </AsyncStatus>
      ) : null}
      {status?.status === 'error' ? <span role="alert">{status.message}</span> : null}
      {status?.status === 'done' ? (
        <AsyncStatus as="span" live="polite">
          Page exported
        </AsyncStatus>
      ) : null}
    </div>
  );
}
