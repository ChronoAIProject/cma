import { useLayoutEffect, useRef } from 'react';
import { focusTarget } from '../../ui/focus';
import type { AgentFileEntry, AgentFilesClient } from '../../api/agentFiles';

export const FILE_RENAMED_NOTICE = 'File renamed.';

export function useFileRename({
  renameFile,
  agentId,
  run,
  load,
  openFile,
  setNotice,
  busy,
  selectedPath,
}: {
  readonly renameFile: AgentFilesClient['rename'];
  readonly agentId: string;
  readonly run: (action: (signal: AbortSignal) => Promise<void>) => Promise<void>;
  readonly load: (path: string, signal: AbortSignal, reason: 'rename') => Promise<boolean>;
  readonly openFile: (file: AgentFileEntry) => Promise<void>;
  readonly setNotice: (notice: string) => void;
  readonly busy: boolean;
  readonly selectedPath?: string;
}) {
  const pendingFocus = useRef<string | undefined>(undefined);
  const selectedRowRef = useRef<HTMLButtonElement>(null);
  const selectedNameRef = useRef<HTMLElement>(null);

  useLayoutEffect(() => {
    if (busy || pendingFocus.current === undefined) return;
    const path = pendingFocus.current;
    pendingFocus.current = undefined;
    if (path !== selectedPath) return;
    // The row can be filtered out or outside the current tree root.
    focusTarget(selectedRowRef.current ?? selectedNameRef.current);
  }, [busy, selectedPath]);

  const rename = (file: AgentFileEntry, name: string) => {
    if (!renameFile) return;
    const parentEnd = file.path.lastIndexOf('/');
    const parent = parentEnd === -1 ? '' : file.path.slice(0, parentEnd);
    const newPath = file.path.slice(0, parentEnd + 1) + name;
    void run(async (signal) => {
      await renameFile(agentId, { path: file.path, new_path: newPath }, { signal });
      signal.throwIfAborted();
      await load(parent, signal, 'rename');
      if (signal.aborted) return;
      setNotice(FILE_RENAMED_NOTICE);
      await openFile({ ...file, path: newPath, name, hidden: name.startsWith('.') });
      if (!signal.aborted) pendingFocus.current = newPath;
    });
  };

  return { rename: renameFile ? rename : undefined, selectedRowRef, selectedNameRef };
}
