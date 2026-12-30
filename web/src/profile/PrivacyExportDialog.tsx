import { useRef, useState } from 'react';
import { ApiError, Cma, TimeoutError, resolveConfig, withOperationDeadline } from '@cma/client';
import { useSessionMutation } from '../data/command';
import { useProfilePages } from '../data/profileReads';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
import { Modal } from '../ui/Modal';
import styles from './PrivacyExportDialog.module.css';

const client = new Cma().privacyExports;
const exportDeadline = resolveConfig({ requestTimeoutMs: 120_000 });

export function PrivacyExportDialog({
  owner,
  onClose,
  getReturnFocus,
}: {
  readonly owner: string;
  readonly onClose: () => void;
  readonly getReturnFocus?: () => HTMLElement | null;
}) {
  const inventory = useProfilePages(owner, client, ['export-agents'], async (cursor, signal) => {
    const page = await client.inventory(owner, cursor, { signal });
    return { items: page.agents, next: page.next ?? undefined };
  });
  const [picked, setPicked] = useState('');
  const [downloadFailure, setDownloadFailure] = useState<string>();
  const selected = picked || inventory.items[0]?.id || '';
  const download = useSessionMutation({
    send: (agent: string, { signal }) =>
      withOperationDeadline(exportDeadline, { signal }, (request) =>
        client.retainedConversation(owner, agent, request),
      ),
  });
  const downloading = download.isPending;
  const loading = inventory.loading;
  const { items, next } = inventory;
  const titleCounts = new Map<string, number>();
  for (const { title } of items) {
    if (title !== null) titleCounts.set(title, (titleCounts.get(title) ?? 0) + 1);
  }
  const error =
    inventory.error === null
      ? downloadFailure
      : items.length === 0
        ? 'The Agent list could not be loaded. Reopen account export to try again.'
        : 'The next page could not be loaded. Select More Agents to try again.';
  const rootRef = useRef<HTMLDivElement>(null);
  const agentSelect = useRef<HTMLSelectElement>(null);
  const { itemRef } = useFocusRecovery({ rootRef, keys: ['more'], fallbackRef: agentSelect });

  const startDownload = async () => {
    if (!selected || loading || downloading) return;
    setDownloadFailure(undefined);
    try {
      saveDownload(await download.run(selected));
    } catch (error) {
      if (!(error instanceof DOMException && error.name === 'AbortError'))
        setDownloadFailure(downloadError(error));
    }
  };

  return (
    <Modal
      open
      title="Export account data"
      description="Download recorded messages and turn outcomes from an Agent you own. Messages may include text shared with other participants."
      onClose={onClose}
      getReturnFocus={getReturnFocus}
      footer={
        <>
          <Button variant="outline" onClick={onClose}>
            Close
          </Button>
          <Button
            variant="primary"
            disabled={loading || downloading || selected === ''}
            onClick={() => void startDownload()}
          >
            {downloading ? 'Preparing download…' : 'Download conversation'}
          </Button>
        </>
      }
    >
      <div ref={rootRef} tabIndex={-1} className={styles.body}>
        <p>
          Workspace and saved-document exports are handled separately. This download covers only
          retained Agent conversations.
        </p>
        {loading && <AsyncStatus kind="loading" message="Loading your Agents…" />}
        {!loading && items.length === 0 && error === undefined && <p>No Agents to export.</p>}
        {items.length > 0 && (
          <label className={styles.field}>
            Agent
            <select
              ref={agentSelect}
              className={styles.select}
              value={selected}
              disabled={downloading}
              onChange={(event) => {
                setPicked(event.target.value);
                setDownloadFailure(undefined);
              }}
            >
              {items.map(({ id, title }) => (
                <option key={id} value={id}>
                  {title !== null && (titleCounts.get(title) ?? 0) > 1
                    ? `${title} (${id})`
                    : (title ?? id)}
                </option>
              ))}
            </select>
          </label>
        )}
        {next && (
          <div ref={itemRef('more')}>
            <Button
              variant="outline"
              size="sm"
              disabled={downloading}
              aria-disabled={loading || undefined}
              onClick={() => {
                if (loading) return;
                setDownloadFailure(undefined);
                inventory.more();
              }}
            >
              More Agents
            </Button>
          </div>
        )}
        {error !== undefined && <Alert tone="error">{error}</Alert>}
      </div>
    </Modal>
  );
}

function downloadError(error: unknown): string {
  if (error instanceof TimeoutError) return 'The download timed out. Try again.';
  if (!(error instanceof ApiError)) {
    return 'The conversation could not be verified or downloaded. Try again.';
  }
  const code = error.code && /^[a-z0-9_]{1,80}$/.test(error.code) ? error.code : undefined;
  const reference = code ? `HTTP ${error.status}, ${code}` : `HTTP ${error.status}`;
  if (code === 'account_deletion_in_progress') {
    return `Account deletion is in progress. Conversation export is unavailable (${reference}).`;
  }
  if (error.status === 401 || code === 'privacy_export_owner_session_required') {
    return `Sign in again as the Agent owner, then retry (${reference}).`;
  }
  if (error.status === 403 || error.status === 404) {
    return `Reopen account export and select an Agent you own (${reference}).`;
  }
  if (error.status === 409) {
    return `The conversation changed during export. Wait for the turn to finish, then retry (${reference}).`;
  }
  return `CMA could not prepare the conversation. Try again later (${reference}).`;
}

function saveDownload(blob: Blob) {
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a');
  try {
    link.href = url;
    link.download = 'cma-retained-conversation.json';
    document.body.append(link);
    link.click();
  } finally {
    link.remove();
    window.setTimeout(() => URL.revokeObjectURL(url), 1000);
  }
}
