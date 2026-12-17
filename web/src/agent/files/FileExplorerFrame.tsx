import {
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  type MouseEventHandler,
  type ReactNode,
  type Ref,
} from 'react';
import { AsyncStatus } from '../../ui/AsyncStatus';
import { focusTarget } from '../../ui/focus';
import { Alert } from '../../ui/Alert';
import { Button } from '../../ui/Button';
import { IconCloseOutline16 } from '../../ui/icons';
import { Modal } from '../../ui/Modal';
import { FilePath } from './FilePaths';
import { absoluteFilePath } from './filePath';
import { ImagePreview } from './ImagePreview';

export function FileExplorerFrame({
  panel,
  embedded = false,
  hidden = false,
  busy,
  onClose,
  expanded,
  children,
}: {
  readonly panel: boolean;
  readonly embedded?: boolean;
  readonly hidden?: boolean;
  readonly busy: boolean;
  readonly onClose: () => void;
  readonly expanded?: { title: string; source: string | Blob; onClose: () => void };
  readonly children: ReactNode;
}) {
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    if (panel && !embedded) focusTarget(heading.current, { preventScroll: true });
  }, [panel, embedded]);
  const imageDialog = expanded ? (
    <Modal
      key="image"
      open
      headless
      title={expanded.title}
      placement="image-viewer-dialog"
      onClose={expanded.onClose}
    >
      <ImagePreview
        expanded
        name={expanded.title}
        source={expanded.source}
        onToggle={expanded.onClose}
      />
    </Modal>
  ) : null;
  if (!panel)
    return (
      imageDialog ?? (
        <Modal
          key="files"
          open
          title="Files"
          description="Browse the persistent /home/ directory."
          placement="agent-files"
          dismissible={!busy}
          onClose={onClose}
        >
          {children}
        </Modal>
      )
    );
  return (
    <>
      <aside
        hidden={hidden}
        inert={hidden || undefined}
        className={`agent-files-panel${embedded ? ' agent-files-panel--embedded' : ''}`}
        aria-label="Agent files"
        onKeyDown={(event) => {
          if (event.key === 'Escape' && !event.defaultPrevented && !busy) {
            event.preventDefault();
            onClose();
          }
        }}
      >
        {embedded ? null : (
          <header className="agent-files-panel__header">
            <h2 ref={heading} tabIndex={-1}>
              Files
            </h2>
            <Button
              size="sm"
              variant="ghost"
              icon={<IconCloseOutline16 />}
              aria-label="Close files"
              disabled={busy}
              onClick={onClose}
            />
          </header>
        )}
        <div className="agent-files-panel__body">{children}</div>
      </aside>
      {imageDialog}
    </>
  );
}

export interface FileConfirmation {
  readonly text: string;
  readonly opener?: HTMLButtonElement;
}

export function FileExplorerAlerts({
  error,
  renameRefreshFailed,
  notice,
  downloading,
  confirm,
  errorRef,
  noticeRef,
  onDismissError,
  onDismissNotice,
  onCancel,
  onConfirm,
}: {
  readonly error?: string;
  readonly renameRefreshFailed: boolean;
  readonly notice?: string;
  readonly downloading: boolean;
  readonly confirm?: FileConfirmation;
  readonly errorRef: Ref<HTMLDivElement>;
  readonly noticeRef: Ref<HTMLDivElement>;
  readonly onDismissError: () => void;
  readonly onDismissNotice: () => void;
  readonly onCancel: () => void;
  readonly onConfirm: () => void;
}) {
  const confirmationText = useId();
  const cancel = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => {
    if (confirm?.opener) focusTarget(cancel.current);
  }, [confirm]);
  return (
    <>
      {error ? (
        <Alert
          ref={errorRef}
          tone="error"
          actions={
            <Button size="sm" onClick={onDismissError}>
              Dismiss
            </Button>
          }
        >
          {error}
        </Alert>
      ) : null}
      {notice ? (
        <Alert
          ref={noticeRef}
          tone="success"
          actions={
            <Button size="sm" onClick={onDismissNotice}>
              Dismiss
            </Button>
          }
        >
          {notice}
        </Alert>
      ) : null}
      {renameRefreshFailed ? (
        <Alert tone="error">Directory refresh failed. Use Refresh files to try again.</Alert>
      ) : null}
      {downloading ? <AsyncStatus kind="loading" message="Downloading file…" /> : null}
      {confirm ? (
        <Alert
          tone="warning"
          actions={
            <>
              <Button
                ref={cancel}
                size="sm"
                aria-describedby={confirmationText}
                onClick={() => {
                  onCancel();
                  focusTarget(confirm.opener);
                }}
              >
                Cancel
              </Button>
              <Button
                size="sm"
                variant="danger"
                aria-describedby={confirmationText}
                onClick={onConfirm}
              >
                Confirm
              </Button>
            </>
          }
        >
          <span id={confirmationText}>{confirm.text}</span>
        </Alert>
      ) : null}
    </>
  );
}

export function UploadRecoveryAlert({
  directory,
  onCheck,
  onDismiss,
}: {
  readonly directory: string;
  readonly onCheck: () => void;
  readonly onDismiss: () => void;
}) {
  return (
    <Alert
      tone="warning"
      title="Upload could not be confirmed"
      actions={
        <>
          <Button size="sm" onClick={onCheck}>
            Check destination
          </Button>
          <Button size="sm" variant="ghost" onClick={onDismiss}>
            Dismiss
          </Button>
        </>
      }
    >
      Check <code>{absoluteFilePath(directory)}</code> before retrying. Select the local files again
      to upload any missing files.
    </Alert>
  );
}

export function FileLocation({
  directory,
  canDelete,
  busy,
  onDelete,
}: {
  readonly directory: string;
  readonly canDelete: boolean;
  readonly busy: boolean;
  readonly onDelete: MouseEventHandler<HTMLButtonElement>;
}) {
  return (
    <footer className="agent-files__location">
      <FilePath label="Current directory" path={directory} />
      {directory && canDelete ? (
        <Button size="sm" variant="danger" disabled={busy} onClick={onDelete}>
          Delete folder
        </Button>
      ) : null}
    </footer>
  );
}
