import { useFileNavigation, type FileNavigationMemory } from './useFileNavigation';
import { FileRoots } from './FilePaths';
import { absoluteFilePath } from './filePath';
import { homeFilePath, type FileChange } from '../fileChanges';
import { ChangedFiles } from './ChangedFiles';
import { useCallback, useEffect, useRef, useState } from 'react';
import {
  PREVIEW_BYTES,
  fileBase64,
  type AgentFileContent,
  type AgentFileEntry,
  type AgentFileError,
  type AgentFilesClient,
} from '../../api/agentFiles';
import { useFileAccessState } from './fileAccessState';
import { FileCreateForm, fileNameIssue } from './FileCreateForm';
import {
  FileExplorerAlerts,
  FileExplorerFrame,
  FileLocation,
  UploadRecoveryAlert,
} from './FileExplorerFrame';
import { FileToolbar, type FileToolbarFocus } from './FileToolbar';
import { FileRail } from './FileRail';
import { canPreviewFile, FilePreview, imageType, textContent } from './FilePreview';
import { ImagePreview } from './ImagePreview';
import { useFileDownload } from './useFileDownload';
import { useInitialFileListing } from './useInitialFileListing';
import { FILE_RENAMED_NOTICE, useFileRename } from './useFileRename';
import { useFileUpload } from './useFileUpload';
import './AgentFiles.css';

export function FileExplorer({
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
  active = true,
  preserveListing = false,
  initialDirectory: suppliedDirectory,
  navigationMemory,
  changes,
}: {
  readonly initialDirectory?: string;
  readonly navigationMemory?: FileNavigationMemory;
  readonly changes?: ReadonlyMap<string, FileChange>;
  readonly panel?: boolean;
  readonly embedded?: boolean;
  readonly active?: boolean;
  readonly preserveListing?: boolean;
  readonly client: AgentFilesClient;
  readonly agentId: string;
  readonly viewerId?: string;
  readonly readOnly: boolean;
  readonly renameEnabled?: boolean;
  readonly onClose: () => void;
  readonly onAccessChanged?: (downloadMessage?: string) => void;
  readonly beginDownload?: () => (message: string) => void;
}) {
  const knownDirectory =
    suppliedDirectory === undefined
      ? undefined
      : homeFilePath(absoluteFilePath(suppliedDirectory) ?? '');
  const initialDirectory = knownDirectory ?? '';
  const [directories, setDirectories] = useState<ReadonlyMap<string, readonly AgentFileEntry[]>>(
    new Map(),
  );
  const [loading, setLoading] = useState<ReadonlySet<string>>(
    new Set([navigationMemory?.read() ?? initialDirectory]),
  );
  const [hidden, setHidden] = useState(false);
  const { initialRoot, rootPath, directory, expanded, navigate, setDirectory, touch } =
    useFileNavigation(initialDirectory, navigationMemory);
  const [selected, setSelected] = useState<AgentFileEntry>();
  const [content, setContent] = useState<AgentFileContent>();
  const [largeImage, setLargeImage] = useState<Blob>();
  const [imageView, setImageView] = useState<'inline' | 'expanded' | 'returned'>('inline');
  const [draft, setDraft] = useState<string>();
  const [reading, setReading] = useState(false);
  const [busy, setBusy] = useState(false);
  const { recovery, dismissRecovery, upload } = useFileUpload(client, agentId, viewerId);
  const [notice, setNotice] = useState<string>();
  const [create, setCreate] = useState<'file' | 'directory'>();
  const [name, setName] = useState('');
  const [confirm, setConfirm] = useState<{
    text: string;
    action: (currentFile?: AgentFileEntry) => void;
  }>();
  const toolbar = useRef<FileToolbarFocus>(null);
  const lifetime = useRef<AbortController | undefined>(undefined);
  const listingRequest = useRef<AbortController | undefined>(undefined);
  const readRequest = useRef<AbortController | undefined>(undefined);
  const mutation = useRef(false);
  const dismissInteractive = useCallback(() => {
    setCreate(undefined);
    setName('');
    setConfirm(undefined);
  }, []);
  const clearSelection = useCallback(() => {
    setSelected(undefined);
    setContent(undefined);
    setLargeImage(undefined);
    setImageView('inline');
    setDraft(undefined);
  }, []);
  const handleDenied = useCallback(
    (cause: AgentFileError, download: boolean) => {
      lifetime.current?.abort();
      listingRequest.current?.abort();
      readRequest.current?.abort();
      dismissInteractive();
      setLoading(new Set());
      setReading(false);
      setBusy(false);
      setDirectories(new Map());
      clearSelection();
      if (download) onAccessChanged?.(cause.message);
      else onAccessChanged?.();
    },
    [clearSelection, dismissInteractive, onAccessChanged],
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
  const dirty = draft !== undefined && content !== undefined && draft !== textContent(content);
  const imageMime = selected && imageType(selected.name);
  const imageSource =
    largeImage ??
    (imageMime && content ? `data:${imageMime};base64,${content.content_base64}` : undefined);
  const closeImage = () => setImageView('returned');
  const load = useCallback(
    async (path: string, signal: AbortSignal, reason?: 'rename') => {
      if (signal.aborted) return false;
      setLoading((value) => new Set([...value, path]));
      try {
        const entries = await client.list(agentId, path, { signal });
        if (!signal.aborted) {
          setDirectories((value) => new Map(value).set(path, entries));
          markListingSuccess(path);
        }
        return !signal.aborted;
      } catch (cause) {
        if (!signal.aborted) markListingFailure(path, cause, reason === 'rename');
        return false;
      } finally {
        if (!signal.aborted)
          setLoading((value) => {
            const next = new Set(value);
            next.delete(path);
            return next;
          });
      }
    },
    [agentId, client, markListingFailure, markListingSuccess],
  );
  useInitialFileListing(
    active,
    preserveListing,
    initialRoot,
    navigationMemory,
    load,
    listingRequest,
  );
  useEffect(() => {
    if (!active) return;
    const request = new AbortController();
    lifetime.current = request;
    return () => {
      request.abort();
      readRequest.current?.abort();
    };
  }, [load, active, initialRoot, navigationMemory]);
  useEffect(() => {
    if (!notice || (notice === FILE_RENAMED_NOTICE && renameRefreshPath !== undefined)) return;
    const timer = setTimeout(() => setNotice(undefined), 4000);
    return () => clearTimeout(timer);
  }, [notice, renameRefreshPath]);
  const navigateDirectory = (path: string, root = false) =>
    navigate(path, root, lifetime.current?.signal, directories.has(path), load);
  const guardDraft = (action: () => void) => {
    if (mutation.current) return;
    touch();
    if (dirty) setConfirm({ text: 'Discard the unsaved changes to this file?', action });
    else action();
  };
  const openFile = async (file: AgentFileEntry) => {
    if (!active || lifetime.current?.signal.aborted) return;
    readRequest.current?.abort();
    const request = new AbortController();
    readRequest.current = request;
    clearSelection();
    setSelected(file);
    setError(undefined);
    if (!canPreviewFile(file)) {
      setReading(false);
      return;
    }
    setReading(true);
    try {
      const mime = imageType(file.name);
      if (mime && file.size_bytes > PREVIEW_BYTES) {
        const blob = await client.download(agentId, file.path, { signal: request.signal });
        if (!request.signal.aborted) {
          markRuntimeReady();
          setLargeImage(blob.slice(0, blob.size, mime));
        }
        return;
      }
      const value = await client.read(agentId, file.path, { signal: request.signal });
      if (!request.signal.aborted) {
        markRuntimeReady();
        setContent(value);
        if (!mime) setDraft(textContent(value));
      }
    } catch (cause) {
      if (!request.signal.aborted) failure(cause);
    } finally {
      if (!request.signal.aborted) setReading(false);
    }
  };
  const run = async (action: (signal: AbortSignal) => Promise<void>, download = false) => {
    const signal = lifetime.current?.signal;
    if (!active || mutation.current || !signal || signal.aborted || denied) return;
    mutation.current = true;
    setBusy(true);
    setError(undefined);
    try {
      await action(signal);
    } catch (cause) {
      if (!signal.aborted) failure(cause, download);
    } finally {
      mutation.current = false;
      setBusy(false);
    }
  };
  const save = () => {
    if (blocked || !selected || !content || draft === undefined || !dirty) return;
    const pending = { file: selected, original: content, draft };
    void run(async (signal) => {
      const encoded = fileBase64(new TextEncoder().encode(pending.draft));
      const saved = await client.write(
        agentId,
        {
          path: pending.file.path,
          content_base64: encoded,
          expected_sha256: pending.original.sha256,
        },
        { signal },
      );
      if (signal.aborted) return;
      setContent({
        ...pending.original,
        sha256: saved.sha256!,
        size_bytes: saved.size_bytes!,
        content_base64: encoded,
      });
      setNotice('File saved.');
      await load(pending.file.path.split('/').slice(0, -1).join('/'), signal);
    });
  };
  const { download, downloading } = useFileDownload({
    client,
    agentId,
    run,
    markRuntimeReady,
    setNotice,
    setError,
    beginDownload,
  });
  const remove = (path: string, folder: boolean) => {
    if (blocked) return;
    setConfirm({
      text: `Delete /home/${path}${folder ? ' and everything inside it' : ''}? This cannot be undone.`,
      action: (currentFile) => {
        const clearsSelection =
          currentFile?.path === path ||
          (folder && currentFile?.path.startsWith(`${path}/`) === true);
        void run(async (signal) => {
          await client.remove(agentId, path, folder, { signal });
          if (signal.aborted) return;
          if (clearsSelection) {
            readRequest.current?.abort();
            clearSelection();
          }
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
      },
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
      toolbar.current?.focusAfterDismiss();
      setCreate(undefined);
      await load(directory, signal);
      if (signal.aborted) return;
      if (!folder)
        await openFile({ path, name, kind: 'file', hidden: name.startsWith('.'), size_bytes: 0 });
      setNotice(folder ? 'Folder created.' : 'File created.');
    });
  };
  const { rename, selectedRowRef, selectedNameRef } = useFileRename({
    renameFile: renameEnabled && !blocked ? client.rename : undefined,
    agentId,
    run,
    load,
    openFile,
    setNotice,
    busy,
    selectedPath: selected?.path,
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
  if (!active) return <p role="status">Checking file access. Your unsaved changes are kept.</p>;
  return (
    <FileExplorerFrame
      panel={panel}
      embedded={embedded}
      busy={busy}
      onClose={() => guardDraft(onClose)}
      expanded={
        imageView === 'expanded' && selected && imageSource
          ? {
              title: selected.name,
              content: (
                <ImagePreview
                  expanded
                  name={selected.name}
                  source={imageSource}
                  onToggle={closeImage}
                />
              ),
              onClose: closeImage,
            }
          : undefined
      }
    >
      <FileRoots directory={knownDirectory} />
      <ChangedFiles
        changes={changes}
        directory={initialDirectory}
        client={client}
        agentId={agentId}
        active={active && !denied}
        busy={busy}
        onError={failure}
        onSelect={(file) => guardDraft(() => void openFile(file))}
      />
      <FileToolbar
        ref={toolbar}
        hidden={hidden}
        onHidden={setHidden}
        busy={busy}
        blockReason={blockReason}
        denied={denied}
        onRefresh={() => {
          const signal = lifetime.current?.signal;
          const path = renameRefreshPath ?? directory;
          if (signal) void load(path, signal, path === renameRefreshPath ? 'rename' : undefined);
        }}
        onCreate={(kind) =>
          guardDraft(() => {
            setCreate(kind);
            setName('');
          })
        }
        onUpload={uploadFiles}
      />
      <FileExplorerAlerts
        error={error}
        renameRefreshFailed={renameRefreshPath !== undefined}
        notice={notice}
        downloading={downloading}
        confirm={confirm?.text}
        restoreFocus={() => toolbar.current?.focusAfterDismiss()}
        onDismissError={() => setError(undefined)}
        onDismissNotice={() => setNotice(undefined)}
        onCancel={() => setConfirm(undefined)}
        onConfirm={() => {
          setConfirm(undefined);
          confirm?.action(selected);
        }}
      />
      {recovery && !busy && !blocked ? (
        <UploadRecoveryAlert
          directory={recovery.directory}
          onCheck={() =>
            void run((signal) => navigate(recovery.directory, true, signal, false, load))
          }
          onDismiss={() => dismissRecovery(recovery.id)}
        />
      ) : null}
      {create && !blocked ? (
        <FileCreateForm
          kind={create}
          name={name}
          busy={busy}
          onName={setName}
          onCancel={() => {
            toolbar.current?.focusAfterDismiss();
            setCreate(undefined);
          }}
          onCreate={createFile}
        />
      ) : null}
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
          selected={selected?.path}
          selectedRowRef={selectedRowRef}
          disabled={busy || denied}
          onRoot={() => void navigateDirectory('', true)}
          onFile={(file) => guardDraft(() => void openFile(file))}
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
          onSave={save}
          onReload={() => selected && guardDraft(() => void openFile(selected))}
          onDownload={() => selected && download(selected)}
          onDelete={() => selected && remove(selected.path, false)}
          onRename={rename}
          selectedNameRef={rename ? selectedNameRef : undefined}
        />
      </div>
      <FileLocation
        directory={directory}
        canDelete={!blocked}
        busy={busy}
        onDelete={() => remove(directory, true)}
      />
    </FileExplorerFrame>
  );
}
