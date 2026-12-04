import { useRef, type Ref, type RefCallback } from 'react';
import { Button } from '../../ui/Button';
import { IconRefreshOutline16, IconPlusOutline16, IconPaperclipOutline16 } from '../../ui/icons';
import { fileBlockLabel, type FileBlockReason } from './fileAccessState';

export function FileToolbar({
  feedbackRef,
  newFileRef,
  newFolderRef,
  hidden,
  onHidden,
  busy,
  blockReason,
  denied,
  onRefresh,
  onCreate,
  onUpload,
}: {
  readonly feedbackRef: RefCallback<HTMLElement>;
  readonly newFileRef: Ref<HTMLButtonElement>;
  readonly newFolderRef: Ref<HTMLButtonElement>;
  readonly hidden: boolean;
  readonly onHidden: (hidden: boolean) => void;
  readonly busy: boolean;
  readonly blockReason?: FileBlockReason;
  readonly denied: boolean;
  readonly onRefresh: () => void;
  readonly onCreate: (kind: 'file' | 'directory') => void;
  readonly onUpload: (files: readonly File[]) => void;
}) {
  const upload = useRef<HTMLInputElement>(null);
  const refreshUnavailable = busy || denied;
  return (
    <div className="agent-files__toolbar">
      <label className="agent-files__hidden">
        <input
          ref={refreshUnavailable ? feedbackRef : undefined}
          type="checkbox"
          checked={hidden}
          onChange={(event) => onHidden(event.target.checked)}
        />{' '}
        Show hidden
      </label>
      <Button
        size="sm"
        ref={refreshUnavailable ? undefined : feedbackRef}
        icon={<IconRefreshOutline16 />}
        aria-label="Refresh files"
        title="Refresh files"
        disabled={refreshUnavailable}
        onClick={onRefresh}
      />
      {blockReason === undefined ? (
        <>
          <Button
            size="sm"
            icon={<IconPlusOutline16 />}
            disabled={busy}
            ref={newFileRef}
            onClick={() => onCreate('file')}
          >
            New file
          </Button>
          <Button
            size="sm"
            ref={newFolderRef}
            disabled={busy}
            onClick={() => onCreate('directory')}
          >
            New folder
          </Button>
          <Button
            size="sm"
            icon={<IconPaperclipOutline16 />}
            disabled={busy}
            onClick={() => upload.current?.click()}
          >
            Upload
          </Button>
          <input
            ref={upload}
            type="file"
            hidden
            multiple
            aria-label="Upload files"
            onChange={(event) => {
              onUpload(Array.from(event.target.files ?? []));
              event.target.value = '';
            }}
          />
        </>
      ) : (
        <span className="agent-files__read-only">{fileBlockLabel(blockReason)}</span>
      )}
    </div>
  );
}
