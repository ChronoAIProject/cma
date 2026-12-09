import { useLayoutEffect, useRef } from 'react';
import { useAgentFileReadProgress, useAgentFileReads } from '../../data/agentFiles/reads';
import type { AgentFileEntry, AgentFilesClient } from '../../api/agentFiles';
import type { FileChange } from '../fileChanges';
import { FileChangeStats } from './FileChangeStats';

export function ChangedFiles({
  changes,
  directory,
  client,
  agentId,
  active,
  busy,
  onSelect,
  restorePreviewOpener,
  onError,
}: {
  readonly changes?: ReadonlyMap<string, FileChange>;
  readonly directory: string;
  readonly client: AgentFilesClient;
  readonly agentId: string;
  readonly active: boolean;
  readonly busy: boolean;
  readonly onSelect: (file: AgentFileEntry, opener: HTMLButtonElement) => void;
  readonly restorePreviewOpener?: (element: HTMLButtonElement | null) => void;
  readonly onError: (cause: unknown) => void;
}) {
  const request = useRef<object | undefined>(undefined);
  const reads = useAgentFileReads(client, agentId, undefined);
  const { loading } = useAgentFileReadProgress(reads);
  useLayoutEffect(
    () => () => {
      request.current = undefined;
      reads.cancel('standalone-directory');
    },
    [active, reads],
  );
  const open = async (path: string, opener: HTMLButtonElement) => {
    if (!active || !reads.ready || busy || request.current) return;
    const attempt = {};
    request.current = attempt;
    try {
      const parent = path.includes('/') ? path.slice(0, path.lastIndexOf('/')) : '';
      const entries = await reads.list(parent);
      if (request.current !== attempt) return;
      const file = entries.find((entry) => entry.path === path && entry.kind === 'file');
      if (!file) throw new Error('The changed file is no longer available.');
      onSelect(file, opener);
    } catch (error) {
      if (request.current === attempt) onError(error);
    } finally {
      if (request.current === attempt) request.current = undefined;
    }
  };
  if (!changes?.size) return null;
  return (
    <section className="changed-files" aria-label="Changed files">
      <h3>Changed files</h3>
      <ul>
        {[...changes.values()].map((change) => (
          <li key={change.path}>
            <button
              type="button"
              ref={restorePreviewOpener}
              data-file-preview-opener={`change:${change.path}`}
              className="changed-files__file"
              disabled={!active || busy || loading.size > 0}
              onClick={(event) => void open(change.path, event.currentTarget)}
              aria-label={`Open changed file ${change.path}`}
            >
              <span className="agent-files__file-label">
                <strong>{change.path.split('/').at(-1)}</strong>
                <span className="agent-files__file-path">
                  {directory && change.path.startsWith(directory + '/')
                    ? change.path.slice(directory.length + 1)
                    : change.path}
                </span>
              </span>
              <span className="agent-files__changes">
                <FileChangeStats change={change} />
              </span>
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}
