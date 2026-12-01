import { useCallback, useEffect, useRef, type MouseEventHandler, type ReactNode } from 'react';
import { Alert } from '../../ui/Alert';
import { Button } from '../../ui/Button';
import { IconCloseOutline16 } from '../../ui/icons';
import { Modal } from '../../ui/Modal';
import { FilePath } from './FilePaths';
import { absoluteFilePath } from './filePath';
import type { AgentFileEntry } from '../../api/agentFiles';

export interface FileConfirmation {
  readonly text: string;
  readonly trigger?: HTMLButtonElement;
  readonly action: (currentFile?: AgentFileEntry) => void;
}

export function FileExplorerFrame({
  panel,
  embedded = false,
  busy,
  onClose,
  expanded,
  children,
}: {
  readonly panel: boolean;
  readonly embedded?: boolean;
  readonly busy: boolean;
  readonly onClose: () => void;
  readonly expanded?: { title: string; content: ReactNode; onClose: () => void };
  readonly children: ReactNode;
}) {
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    if (panel && !embedded) heading.current?.focus({ preventScroll: true });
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
      {expanded.content}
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

export function FileExplorerAlerts({
  error,
  renameRefreshFailed,
  notice,
  downloading,
  confirm,
  selected,
  restoreFocus,
  onDismissError,
  onDismissNotice,
  onCloseConfirmation,
}: {
  readonly error?: string;
  readonly renameRefreshFailed: boolean;
  readonly notice?: string;
  readonly downloading: boolean;
  readonly confirm?: FileConfirmation;
  readonly selected?: AgentFileEntry;
  readonly restoreFocus: (whileBusy?: boolean) => void;
  readonly onDismissError: () => void;
  readonly onDismissNotice: () => void;
  readonly onCloseConfirmation: () => void;
}) {
  const dismiss = (close: () => void) => {
    // Move focus before the active Dismiss button is removed.
    restoreFocus();
    close();
  };
  const confirmationRef = useCallback(
    (node: HTMLDivElement | null) => {
      if (node === null) return;
      return () => {
        if (node.contains(node.ownerDocument.activeElement)) restoreFocus(true);
      };
    },
    [restoreFocus],
  );
  return (
    <>
      {error ? (
        <Alert
          tone="error"
          actions={
            <Button size="sm" onClick={() => dismiss(onDismissError)}>
              Dismiss
            </Button>
          }
        >
          {error}
        </Alert>
      ) : null}
      {notice ? (
        <Alert
          tone="success"
          actions={
            <Button size="sm" onClick={() => dismiss(onDismissNotice)}>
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
      {downloading ? <p role="status">Downloading file…</p> : null}
      {confirm ? (
        <Alert
          ref={confirmationRef}
          tone="warning"
          actions={
            <>
              <Button
                size="sm"
                autoFocus={confirm.trigger !== undefined}
                onClick={() => {
                  const trigger = confirm.trigger;
                  if (trigger?.isConnected && !trigger.disabled) trigger.focus();
                  else restoreFocus();
                  onCloseConfirmation();
                }}
              >
                Cancel
              </Button>
              <Button
                size="sm"
                variant="danger"
                onClick={() => {
                  if (confirm.trigger) restoreFocus(true);
                  onCloseConfirmation();
                  confirm.action(selected);
                }}
              >
                Confirm
              </Button>
            </>
          }
        >
          {confirm.text}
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
