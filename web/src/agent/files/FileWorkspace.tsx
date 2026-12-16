import { createRequestCancellation } from '@cma/client';
import type { FileSaveScope } from '../../data/agentFiles/save';
import { useAgentFileCommand } from '../../data/agentFiles/commands';
import { AsyncStatus } from '../../ui/AsyncStatus';
import { restoreOpenerFocus } from '../../ui/focus';
import { useAgentFileReadProgress, type useAgentFileReads } from '../../data/agentFiles/reads';
import type { FileExplorerProps } from './FileExplorer';
import { useChangedDirectory } from './useChangedDirectory';
import { useFileNavigation } from './useFileNavigation';
import { FileRoots } from './FilePaths';
import { absoluteFilePath } from './filePath';
import { homeFilePath } from '../fileChanges';
import { ChangedFiles } from './ChangedFiles';
import { useCallback, useEffect, useRef, useState } from 'react';
import {
  PREVIEW_BYTES,
  type AgentFileContent,
  type AgentFileEntry,
  type AgentFileError,
} from '../../api/agentFiles';
import { useFileAccessState } from './fileAccessState';
import { fileNameIssue } from './FileCreateForm';
import { FileExplorerControls } from './FileExplorerControls';
import {
  FileExplorerFrame,
  FileLocation,
  UploadRecoveryAlert,
  type FileConfirmation,
} from './FileExplorerFrame';
import { FileRail } from './FileRail';
import { canPreviewFile, FilePreview, imageType, textContent } from './FilePreview';
import { useFileCreation } from './useFileCreation';
import { useFileDownload } from './useFileDownload';
import { useFileDeletePermission } from './useFileDeletePermission';
import { useInitialFileListing } from './useInitialFileListing';
import { useFileRename } from './useFileRename';
import { useFileUpload } from './useFileUpload';
import { useFileDraftNavigation } from './useFileDraftNavigation';
import { useFileWorkspaceSave } from './useFileWorkspaceSave';
import './AgentFiles.css';

export function FileWorkspace({
  client,
  agentId,
  viewerId,
  readOnly,
  renameEnabled = false,
  onClose,
  onAccessChanged,
  beginDownload,
  panel = false,
  embedded = false,
  active,
  filesVisible = active,
  retainSaveEditor = false,
  saveScope,
  preserveListing = false,
  initialDirectory: suppliedDirectory,
  navigationMemory,
  changes,
  reads,
}: FileExplorerProps & {
  readonly active: boolean;
  readonly reads: ReturnType<typeof useAgentFileReads>;
  readonly saveScope: FileSaveScope;
}) {
  const knownDirectory =
    suppliedDirectory === undefined
      ? undefined
      : homeFilePath(absoluteFilePath(suppliedDirectory) ?? '');
  const initialDirectory = knownDirectory ?? '';
  const [directories, setDirectories] = useState<ReadonlyMap<string, readonly AgentFileEntry[]>>(
    new Map(),
  );
  const { loading, reading } = useAgentFileReadProgress(reads);
  const [hidden, setHidden] = useState(false);
  const { initialRoot, rootPath, directory, expanded, navigate, setDirectory, touch } =
    useFileNavigation(initialDirectory, navigationMemory);
  const [selection, setSelection] = useState<{
    file: AgentFileEntry;
    opener?: HTMLButtonElement;
  }>();
  const selected = selection?.file;
  const [content, setContent] = useState<AgentFileContent>();
  const [largeImage, setLargeImage] = useState<Blob>();
  const [imageView, setImageView] = useState<'inline' | 'expanded' | 'returned'>('inline');
  const [draft, setDraft] = useState<string>();
  const command = useAgentFileCommand();
  const { recovery, dismissRecovery, upload } = useFileUpload(client, agentId, viewerId);
  const [notice, setNotice] = useState<string>();
  const { create, name, inputRef, setName, openCreation, clearCreation } = useFileCreation();
  const [confirm, setConfirm] = useState<
    FileConfirmation &
      (
        | { readonly kind: 'discard'; readonly action: () => void }
        | { readonly kind: 'delete'; readonly path: string; readonly folder: boolean }
      )
  >();
  const lifetime = useRef<AbortController | undefined>(undefined);
  const previewRevision = useRef(0);
  const cancelInitialListing = useCallback(() => reads.cancel('standalone-directory'), [reads]);
  const cancelPreview = useCallback(() => {
    ++previewRevision.current;
    reads.cancel('preview');
  }, [reads]);
  const mutation = useRef(false);
  const dismissInteractive = useCallback(() => {
    clearCreation();
    setConfirm(undefined);
  }, [clearCreation]);
  const selectPreview = useCallback(
    (next?: typeof selection) => {
      cancelPreview();
      setSelection(next);
      setContent(undefined);
      setLargeImage(undefined);
      setImageView('inline');
      setDraft(undefined);
    },
    [cancelPreview],
  );
  const handleDenied = useCallback(
    (cause: AgentFileError, download: boolean) => {
      lifetime.current?.abort();
      cancelInitialListing();
      dismissInteractive();
      setDirectories(new Map());
      selectPreview();
      if (download) onAccessChanged?.(cause.message);
      else onAccessChanged?.();
    },
    [cancelInitialListing, selectPreview, dismissInteractive, onAccessChanged],
  );
  const {
    denied,
    error,
    renameRefreshPath,
    blockReason,
    blocked,
    setError,
    markRuntimeReady,
    markListingSuccess,
    markListingFailure,
    failure,
  } = useFileAccessState({
    readOnly,
    onDenied: handleDenied,
    onRuntimeUnavailable: dismissInteractive,
  });
  const canWrite = active && !blocked;
  const writeAllowed = useRef(canWrite);
  useFileDeletePermission(canWrite, writeAllowed, confirm?.kind, setConfirm);

  const dirty = draft !== undefined && content !== undefined && draft !== textContent(content);
  const imageMime = selected && imageType(selected.name);
  const imageSource =
    largeImage ??
    (imageMime && content ? `data:${imageMime};base64,${content.content_base64}` : undefined);
  const closeImage = () => setImageView('returned');
  const load = useCallback(
    async (path: string, signal?: AbortSignal, reason?: 'rename') => {
      if (signal?.aborted) return false;
      try {
        const entries = await reads.list(path, signal);
        if (!signal?.aborted) {
          setDirectories((value) => new Map(value).set(path, entries));
          markListingSuccess(path);
        }
        return !signal?.aborted;
      } catch (cause) {
        if (!signal?.aborted && !(cause instanceof DOMException && cause.name === 'AbortError'))
          markListingFailure(path, cause, reason === 'rename');
        return false;
      }
    },
    [reads, markListingFailure, markListingSuccess],
  );
  const saving = useFileWorkspaceSave({
    scope: saveScope,
    active,
    visible: filesVisible,
    retainable: retainSaveEditor && !denied,
    writable: canWrite,
    path: selected?.path,
    content,
    draft,
    mutation,
    setContent,
    setDraft,
    setError,
    setNotice,
    failure,
    listing: { directory, load, lifetime },
  });
  const { navigationPrompt } = useFileDraftNavigation(dirty, saving.pending);
  const busy = command.isPending || saving.pending;
  const readActive = active && (filesVisible || !saving.retainEditor);
  const downloading = command.isPending && command.input?.download === true;
  useInitialFileListing(
    readActive,
    preserveListing,
    initialRoot,
    navigationMemory,
    load,
    cancelInitialListing,
  );
  useEffect(() => {
    if (!readActive) return;
    const request = createRequestCancellation();
    lifetime.current = request;
    return () => {
      request.abort();
      cancelPreview();
    };
  }, [load, readActive, initialRoot, navigationMemory, cancelPreview]);
  useChangedDirectory(directory, changes, readActive, directories.has(directory), lifetime, load);
  const navigateDirectory = (path: string, root = false) =>
    navigate(path, root, lifetime.current?.signal, directories.has(path), load);
  const guardDraft = (action: () => void) => {
    if (mutation.current || saving.isPending() || !active) return;
    touch();
    if (dirty)
      setConfirm({
        kind: 'discard',
        text: 'Discard the unsaved changes to this file?',
        action: () => {
          saving.discard(selected?.path);
          action();
        },
      });
    else action();
  };
  const openFile = async (file: AgentFileEntry, opener?: HTMLButtonElement) => {
    if (!active || lifetime.current?.signal.aborted) return;
    selectPreview({ file, opener });
    const revision = previewRevision.current;
    setError(undefined);
    if (!canPreviewFile(file)) return;
    try {
      const mime = imageType(file.name);
      if (mime && file.size_bytes > PREVIEW_BYTES) {
        const blob = await reads.image(file.path);
        if (revision === previewRevision.current) {
          markRuntimeReady();
          setLargeImage(blob.slice(0, blob.size, mime));
        }
        return;
      }
      const value = await reads.content(file.path);
      if (revision === previewRevision.current) {
        markRuntimeReady();
        if (mime) setContent(value);
        else setDraft(saving.applyTextRead(value));
      }
    } catch (cause) {
      if (revision === previewRevision.current) failure(cause);
    }
  };
  const selectFile = (file: AgentFileEntry, opener?: HTMLButtonElement) => {
    if (saving.pendingPath === file.path && !selected && !mutation.current) {
      void openFile(file, opener);
    } else {
      guardDraft(() => void openFile(file, opener));
    }
  };
  const run = async (action: (signal: AbortSignal) => Promise<void>, download = false) => {
    const signal = lifetime.current?.signal;
    if (!active || mutation.current || saving.isPending() || !signal || signal.aborted || denied)
      return;
    mutation.current = true;
    setError(undefined);
    try {
      await command.run({ action, lifetime: signal, download });
    } catch (cause) {
      if (!signal.aborted) failure(cause, download);
    } finally {
      mutation.current = false;
    }
  };
  const download = useFileDownload({
    read: reads.download,
    run,
    markRuntimeReady,
    setNotice,
    setError,
    beginDownload,
  });
  const requestDelete = (path: string, folder: boolean, opener: HTMLButtonElement) => {
    if (!canWrite || busy) return;
    setConfirm({
      kind: 'delete',
      path,
      folder,
      opener,
      text: `Delete /home/${path}${folder ? ' and everything inside it' : ''}? This cannot be undone.`,
    });
  };
  const confirmDelete = (path: string, folder: boolean) => {
    if (!canWrite || busy) return;
    const clearsSelection =
      selected?.path === path || (folder && selected?.path.startsWith(`${path}/`) === true);
    void run(async (signal) => {
      // The command can start after the click that admitted it.
      if (!writeAllowed.current) return;
      await client.remove(agentId, path, folder, { signal });
      if (signal.aborted) return;
      if (clearsSelection) selectPreview();
      const parent = path.split('/').slice(0, -1).join('/');
      if (folder) {
        setDirectory(parent);
        setDirectories(
          (current) =>
            new Map([...current].filter(([k]) => k !== path && !k.startsWith(`${path}/`))),
        );
      }
      setNotice('Deleted.');
      await load(parent, signal);
    });
  };
  const createFile = () => {
    if (blocked || !create) return;
    if (fileNameIssue(name)) return;
    const path = (directory ? `${directory}/` : '') + name;
    const folder = create === 'directory';
    void run(async (signal) => {
      await client.write(agentId, { path, content_base64: '', directory: folder }, { signal });
      if (signal.aborted) return;
      await load(directory, signal);
      if (signal.aborted) return;
      if (!folder)
        await openFile({ path, name, kind: 'file', hidden: name.startsWith('.'), size_bytes: 0 });
      if (signal.aborted) return;
      // Keep the form mounted until the toolbar can take focus again.
      clearCreation();
      setNotice(folder ? 'Folder created.' : 'File created.');
    });
  };
  const rename = useFileRename({
    renameFile: renameEnabled && !blocked ? client.rename : undefined,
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
  });
  const uploadFiles = (files: readonly File[]) => {
    if (blocked || !files.length) return;
    touch();
    void run(async (signal) => {
      await upload(files, directory, signal, () => load(directory, signal));
      await load(directory, signal);
      if (!signal.aborted)
        setNotice(`${files.length} file${files.length === 1 ? '' : 's'} uploaded.`);
    });
  };
  if (!active && !saving.retainEditor)
    return (
      <>
        {navigationPrompt}
        <AsyncStatus kind="loading" message="Checking file access. Your unsaved changes are kept." />
      </>
    );
  return (
    <FileExplorerFrame
      hidden={!active}
      panel={panel}
      embedded={embedded}
      busy={busy}
      onClose={() => guardDraft(onClose)}
      expanded={
        active && imageView === 'expanded' && selected && imageSource
          ? { title: selected.name, source: imageSource, onClose: closeImage }
          : undefined
      }
    >
      {navigationPrompt}
      <FileRoots directory={knownDirectory} />
      <ChangedFiles
        changes={changes}
        directory={initialDirectory}
        client={client}
        agentId={agentId}
        active={readActive && !denied}
        busy={busy}
        onError={failure}
        onSelect={selectFile}
      />
      <FileExplorerControls
        toolbar={{
          hidden,
          onHidden: setHidden,
          busy,
          blockReason,
          denied,
          onRefresh: () => rename.refresh(directory, lifetime.current?.signal),
          onCreate: (kind) => openCreation(kind, guardDraft),
          onUpload: uploadFiles,
        }}
        alerts={{
          error,
          renameRefreshFailed: renameRefreshPath !== undefined,
          notice,
          downloading,
          confirm: readActive && (canWrite || confirm?.kind !== 'delete') ? confirm : undefined,
          onDismissError: () => setError(undefined),
          onDismissNotice: () => setNotice(undefined),
          onCancel: () => setConfirm(undefined),
          onConfirm: () => {
            setConfirm(undefined);
            if (confirm?.kind === 'delete') confirmDelete(confirm.path, confirm.folder);
            else confirm?.action();
          },
        }}
        creation={
          active && create && !blocked
            ? {
                kind: create,
                inputRef,
                name,
                busy,
                onName: setName,
                onCancel: clearCreation,
                onCreate: createFile,
              }
            : undefined
        }
      >
        {recovery && !busy && !blocked ? (
          <UploadRecoveryAlert
            directory={recovery.directory}
            onCheck={() =>
              void run((signal) => navigate(recovery.directory, true, signal, false, load))
            }
            onDismiss={() => dismissRecovery(recovery.id)}
          />
        ) : null}
      </FileExplorerControls>
      <div
        className="agent-files__layout"
        onDragOver={(event) => {
          if (!blocked && event.dataTransfer.types.includes('Files')) event.preventDefault();
        }}
        onDrop={(event) => {
          if (blocked || !event.dataTransfer.files.length) return;
          event.preventDefault();
          uploadFiles(Array.from(event.dataTransfer.files));
        }}
      >
        <FileRail
          rootPath={rootPath}
          directory={directory}
          directories={directories}
          loading={loading}
          expanded={expanded}
          changes={changes}
          hidden={hidden}
          {...rename.railProps}
          disabled={command.isPending || (saving.pending && !!selected) || denied}
          onRoot={() => void navigateDirectory('', true)}
          onFile={selectFile}
          onDirectory={(path) => void navigateDirectory(path)}
        />
        <FilePreview
          file={selected}
          content={content}
          draft={draft}
          loading={reading}
          busy={busy}
          readOnly={blocked}
          imageSource={imageSource}
          focusExpandImage={!panel && imageView === 'returned'}
          onExpandImage={() => setImageView('expanded')}
          onDraft={setDraft}
          onSave={saving.save}
          hiddenEditor={!readActive}
          onReload={() => selection && selectFile(selection.file, selection.opener)}
          onClose={() =>
            guardDraft(() => {
              const opener = selection?.opener?.isConnected
                ? selection.opener
                : rename.railProps.selectedRowRef.current;
              restoreOpenerFocus(opener);
              selectPreview();
            })
          }
          onDownload={() => selected && download(selected)}
          onDelete={(event) => selected && requestDelete(selected.path, false, event.currentTarget)}
          {...rename.previewProps}
        />
      </div>
      <FileLocation
        directory={directory}
        canDelete={!blocked}
        busy={busy}
        onDelete={(event) => requestDelete(directory, true, event.currentTarget)}
      />
    </FileExplorerFrame>
  );
}
