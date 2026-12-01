import { useImperativeHandle, useRef, type Ref } from 'react';
import { Button } from '../../ui/Button';
import { IconRefreshOutline16, IconPlusOutline16, IconPaperclipOutline16 } from '../../ui/icons';
import { fileBlockLabel, type FileBlockReason } from './fileAccessState';
import type { FileCreationKind } from './FileCreateForm';

export interface FileToolbarFocus {
  focusAfterDismiss(): void;
  focusCreationTrigger(kind: FileCreationKind): void;
}

export function FileToolbar({
  ref,
  hidden,
  onHidden,
  busy,
  blockReason,
  denied,
  onRefresh,
  onCreate,
  onUpload,
}: {
  readonly ref?: Ref<FileToolbarFocus>;
  readonly hidden: boolean;
  readonly onHidden: (hidden: boolean) => void;
  readonly busy: boolean;
  readonly blockReason?: FileBlockReason;
  readonly denied: boolean;
  readonly onRefresh: () => void;
  readonly onCreate: (kind: FileCreationKind) => void;
  readonly onUpload: (files: readonly File[]) => void;
}) {
  const upload = useRef<HTMLInputElement>(null);
  const showHidden = useRef<HTMLInputElement>(null);
  const refresh = useRef<HTMLButtonElement>(null);
  const newFile = useRef<HTMLButtonElement>(null);
  const newFolder = useRef<HTMLButtonElement>(null);
  useImperativeHandle(ref, () => {
    const focusAfterDismiss = () => {
      const button = refresh.current;
      (button && !button.disabled ? button : showHidden.current)?.focus();
    };
    return {
      focusAfterDismiss,
      focusCreationTrigger(kind) {
        const opener = kind === 'file' ? newFile.current : newFolder.current;
        if (opener && !opener.disabled) opener.focus();
        else focusAfterDismiss();
      },
    };
  }, []);
  return (
    <div className="agent-files__toolbar">
      <label className="agent-files__hidden">
        <input
          ref={showHidden}
          type="checkbox"
          checked={hidden}
          onChange={(event) => onHidden(event.target.checked)}
        />{' '}
        Show hidden
      </label>
      <Button
        size="sm"
        ref={refresh}
        icon={<IconRefreshOutline16 />}
        aria-label="Refresh files"
        title="Refresh files"
        disabled={busy || denied}
        onClick={onRefresh}
      />
      {blockReason === undefined ? (
        <>
          <Button
            ref={newFile}
            size="sm"
            icon={<IconPlusOutline16 />}
            disabled={busy}
            onClick={() => onCreate('file')}
          >
            New file
          </Button>
          <Button ref={newFolder} size="sm" disabled={busy} onClick={() => onCreate('directory')}>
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
