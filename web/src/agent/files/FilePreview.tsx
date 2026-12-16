import {
  useCallback,
  useContext,
  useRef,
  useState,
  type ComponentProps,
  type MouseEventHandler,
  type Ref,
  type RefObject,
} from 'react';
import {
  PREVIEW_BYTES,
  MAX_FILE_BYTES,
  fileBytes,
  type AgentFileContent,
  type AgentFileEntry,
} from '../../api/agentFiles';
import { AsyncStatus } from '../../ui/AsyncStatus';
import { focusTarget } from '../../ui/focus';
import { Button } from '../../ui/Button';
import { IconDownloadOutline16, IconEditOutline16, IconTrashOutline16 } from '../../ui/icons';
import { SelectedFilePath } from './FilePaths';
import { ImagePreview } from './ImagePreview';
import { FileCreateForm } from './FileCreateForm';
import { usePresenceExiting } from '../../ui/Presence';
import { DeliverablePreviewContext } from '../previewSelection';
import { HtmlPreview, htmlPreviewEnabled } from '../../preview/HtmlPreview';

export function textContent(content: AgentFileContent): string | undefined {
  try {
    const bytes = fileBytes(content.content_base64);
    if (bytes.includes(0)) return undefined;
    return new TextDecoder('utf-8', { fatal: true }).decode(bytes);
  } catch {
    return undefined;
  }
}
export function imageType(name: string): string | undefined {
  const extension = name.toLowerCase().split('.').at(-1);
  return (
    {
      png: 'image/png',
      jpg: 'image/jpeg',
      jpeg: 'image/jpeg',
      gif: 'image/gif',
      webp: 'image/webp',
      avif: 'image/avif',
    } as Record<string, string>
  )[extension ?? ''];
}
export function canPreviewFile(file: AgentFileEntry): boolean {
  return file.size_bytes <= (imageType(file.name) ? MAX_FILE_BYTES : PREVIEW_BYTES);
}

export function useFileImagePreview(file?: AgentFileEntry, content?: AgentFileContent) {
  const [largeImage, setLargeImage] = useState<Blob>();
  const [view, setView] = useState<'inline' | 'expanded' | 'returned'>('inline');
  const mime = file && imageType(file.name);
  const source =
    largeImage ?? (mime && content ? `data:${mime};base64,${content.content_base64}` : undefined);
  const reset = useCallback(() => {
    setLargeImage(undefined);
    setView('inline');
  }, []);
  const expanded =
    view === 'expanded' && file && source
      ? { title: file.name, source, onClose: () => setView('returned') }
      : undefined;
  return {
    source,
    expanded,
    returned: view === 'returned',
    setLargeImage,
    reset,
    expand: () => setView('expanded'),
  };
}

export function FilePreview({
  file,
  editorRef,
  content,
  draft,
  loading,
  busy,
  readOnly,
  imageSource,
  focusExpandImage,
  hiddenEditor = false,
  onExpandImage,
  onDraft,
  onSave,
  onReload,
  onDownload,
  onClose,
  onDelete,
  onRename,
  renameForm,
  selectedNameRef,
}: {
  readonly file?: AgentFileEntry;
  readonly editorRef?: RefObject<HTMLTextAreaElement | null>;
  readonly content?: AgentFileContent;
  readonly draft?: string;
  readonly loading: boolean;
  readonly busy: boolean;
  readonly readOnly: boolean;
  readonly imageSource?: string | Blob;
  readonly focusExpandImage?: boolean;
  readonly hiddenEditor?: boolean;
  readonly onExpandImage?: () => void;
  readonly onDraft: (value: string) => void;
  readonly onSave: () => void;
  readonly onReload: () => void;
  readonly onDownload: () => void;
  readonly onClose: () => void;
  readonly onDelete: MouseEventHandler<HTMLButtonElement>;
  readonly onRename?: MouseEventHandler<HTMLButtonElement>;
  readonly renameForm?: ComponentProps<typeof FileCreateForm>;
  readonly selectedNameRef?: Ref<HTMLElement>;
}) {
  const localEditor = useRef<HTMLTextAreaElement>(null);
  const editor = editorRef ?? localEditor;
  const original = content && draft !== undefined ? textContent(content) : undefined;
  const dirty = draft !== undefined && draft !== original;
  const hiddenForDeliverable = !!useContext(DeliverablePreviewContext)?.selected;
  const exiting = usePresenceExiting();
  const inactive = (hiddenForDeliverable || exiting) && !hiddenEditor;
  const html = !!file && original !== undefined && htmlPreviewEnabled(file.name);
  const code =
    file && draft !== undefined ? (
      <>
        <textarea
          ref={editor}
          className="agent-files__editor"
          aria-label={`Contents of ${file.name}`}
          value={draft}
          readOnly={readOnly || busy || !!renameForm}
          spellCheck={false}
          onChange={(event) => onDraft(event.target.value)}
          onKeyDown={(event) => {
            if ((event.metaKey || event.ctrlKey) && event.key === 's') {
              event.preventDefault();
              if (!readOnly && dirty && !busy) onSave();
            }
          }}
        />
        {!readOnly ? (
          <div className="agent-files__editor-footer">
            <Button size="sm" disabled={busy || !dirty} onClick={onReload}>
              Reload file
            </Button>
            <Button
              size="sm"
              variant="primary"
              disabled={busy || !dirty}
              onClick={() => {
                focusTarget(editor.current);
                onSave();
              }}
            >
              {busy ? 'Saving…' : 'Save'}
            </Button>
          </div>
        ) : null}
      </>
    ) : null;
  return (
    <section
      className="agent-files__preview"
      data-file-selected={file !== undefined}
      aria-label="File preview"
      aria-busy={loading}
    >
      {!file ? (
        <p className="agent-files__empty">Select a file to preview it.</p>
      ) : (
        <>
          <header className="agent-files__file-header">
            <code
              ref={selectedNameRef}
              tabIndex={selectedNameRef ? -1 : undefined}
              title={`/home/${file.path}`}
            >
              {file.name}
            </code>
            {dirty ? <span aria-label="Unsaved changes">Unsaved</span> : null}
            <div className="agent-files__actions">
              {html && !loading ? null : (
                <Button
                  size="sm"
                  icon={<IconDownloadOutline16 />}
                  aria-label="Download file"
                  title="Download file"
                  disabled={busy}
                  onClick={onDownload}
                />
              )}
              {!readOnly && onRename && file.kind === 'file' ? (
                <Button
                  size="sm"
                  icon={<IconEditOutline16 />}
                  aria-label="Rename file"
                  title={dirty ? 'Save or reload your changes before renaming' : 'Rename file'}
                  disabled={busy || dirty || !!renameForm}
                  onClick={onRename}
                />
              ) : null}
              {!readOnly ? (
                <Button
                  size="sm"
                  icon={<IconTrashOutline16 />}
                  aria-label="Delete file"
                  title="Delete file"
                  disabled={busy}
                  onClick={onDelete}
                />
              ) : null}
            </div>
          </header>
          <SelectedFilePath key={`path:${file.path}`} path={file.path} />
          {renameForm && !readOnly && onRename ? <FileCreateForm {...renameForm} /> : null}
          {loading ? (
            <AsyncStatus kind="loading" message="Opening file…" />
          ) : imageSource && onExpandImage ? (
            <ImagePreview
              key={`image:${file.path}`}
              source={imageSource}
              name={file.name}
              initialFocus={focusExpandImage}
              onToggle={onExpandImage}
            />
          ) : draft !== undefined ? (
            html && !inactive ? (
              <HtmlPreview
                key={file.path}
                name={file.name}
                source={draft}
                editor={code}
                busy={busy}
                suspended={hiddenEditor}
                onDownload={onDownload}
                onClose={onClose}
              />
            ) : (
              code
            )
          ) : !content && canPreviewFile(file) ? (
            <div>
              <AsyncStatus kind="refresh" message="File preview unavailable." />
              <Button size="sm" disabled={busy} onClick={onReload}>
                Retry preview
              </Button>
            </div>
          ) : (
            <AsyncStatus
              kind="empty"
              className="agent-files__empty"
              message={
                htmlPreviewEnabled(file.name) && file.size_bytes > PREVIEW_BYTES
                  ? 'This file exceeds the 1 MiB preview limit.'
                  : 'Preview unavailable. Download this file to view its contents.'
              }
            />
          )}
        </>
      )}
    </section>
  );
}
