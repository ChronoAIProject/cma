import { useEffect, useLayoutEffect, useRef, useState, type ComponentProps } from 'react';
import { focusTarget } from '../../ui/focus';
import type { AgentFileEntry, AgentFilesClient } from '../../api/agentFiles';
import type { FileCreateForm } from './FileCreateForm';
import type { FilePreview } from './FilePreview';

const FILE_RENAMED_NOTICE = 'File renamed.';

export function useFileRename({
  renameFile,
  agentId,
  run,
  load,
  openFile,
  setNotice,
  notice,
  renameRefreshPath,
  busy,
  selected,
  canWrite,
  dirty,
  clearCreation,
}: {
  readonly renameFile: AgentFilesClient['rename'];
  readonly agentId: string;
  readonly run: (action: (signal: AbortSignal) => Promise<void>) => Promise<void>;
  readonly load: (path: string, signal: AbortSignal, reason?: 'rename') => Promise<boolean>;
  readonly openFile: (file: AgentFileEntry) => Promise<void>;
  readonly setNotice: (notice: string | undefined) => void;
  readonly notice?: string;
  readonly renameRefreshPath?: string;
  readonly busy: boolean;
  readonly selected?: AgentFileEntry;
  readonly canWrite: boolean;
  readonly dirty: boolean;
  readonly clearCreation: () => void;
}) {
  const [editing, setEditing] = useState<{
    file: AgentFileEntry;
    name: string;
    opener: HTMLButtonElement;
  }>();
  const cancelledFocus = useRef<HTMLButtonElement | undefined>(undefined);
  const pendingFocus = useRef<string | undefined>(undefined);
  const selectedRowRef = useRef<HTMLButtonElement>(null);
  const selectedNameRef = useRef<HTMLElement>(null);
  const selectedPath = selected?.path;

  if (editing && (!renameFile || editing.file.path !== selectedPath)) setEditing(undefined);

  useEffect(() => {
    if (!notice || (notice === FILE_RENAMED_NOTICE && renameRefreshPath !== undefined)) return;
    const timer = setTimeout(() => setNotice(undefined), 4000);
    return () => clearTimeout(timer);
  }, [notice, renameRefreshPath, setNotice]);

  useLayoutEffect(() => {
    if (editing || !cancelledFocus.current) return;
    focusTarget(cancelledFocus.current);
    cancelledFocus.current = undefined;
  }, [editing]);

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

  const requestRename = (file: AgentFileEntry, opener: HTMLButtonElement) => {
    if (!canWrite || !renameFile || busy || dirty || file.kind !== 'file') return;
    clearCreation();
    if (selectedPath !== file.path) void openFile(file);
    setEditing({ file, name: file.name, opener });
  };
  const form: ComponentProps<typeof FileCreateForm> | undefined =
    editing && renameFile && editing.file.path === selectedPath
      ? {
          kind: 'file',
          renameFrom: editing.file.name,
          name: editing.name,
          busy,
          onName: (name) => setEditing({ ...editing, name }),
          onCancel: () => {
            cancelledFocus.current = editing.opener;
            setEditing(undefined);
          },
          onCreate: () => rename(editing.file, editing.name),
        }
      : undefined;

  const previewProps: Pick<
    ComponentProps<typeof FilePreview>,
    'onRename' | 'renameForm' | 'selectedNameRef'
  > = {
    onRename: renameFile
      ? (event) => selected && requestRename(selected, event.currentTarget)
      : undefined,
    renameForm: form,
    selectedNameRef: renameFile ? selectedNameRef : undefined,
  };

  return {
    railProps: {
      selected: selectedPath,
      selectedRowRef,
      onRename: renameFile ? requestRename : undefined,
      renameDisabledReason: dirty ? 'Save or reload your changes before renaming' : undefined,
    },
    previewProps,
    refresh: (directory: string, signal?: AbortSignal) => {
      const path = renameRefreshPath ?? directory;
      if (signal) void load(path, signal, path === renameRefreshPath ? 'rename' : undefined);
    },
  };
}
