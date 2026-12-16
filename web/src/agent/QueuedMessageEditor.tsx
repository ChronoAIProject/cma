import { useQueuedMessageMutation } from '../data/queuedMessageMutation';
import { AsyncStatus } from '../ui/AsyncStatus';
import { useCallback, useId, useLayoutEffect, useRef, useState, type SetStateAction } from 'react';
import { Button } from '../ui/Button';
import { IconCloseOutline16, IconPaperclipOutline16 } from '../ui/icons';
import { usePresenceExiting } from '../ui/Presence';
import {
  attachmentLimit,
  attachmentMarker,
  attachmentOnlyPrompt,
  describeAttachment,
  splitAttachmentMessage,
  toMessageAttachment,
  transferredFiles,
  type DraftAttachment,
  type UploadAttachment,
} from './attachments';
import { ComposerAttachmentPicker, ComposerAttachments } from './ComposerAttachments';
import { useComposerAttachments } from './useComposerAttachments';
import sizing from '../ui/AutosizeTextarea.module.css';
import styles from './QueuedMessageEditor.module.css';

/** Existing attachments remain server-issued references; only new files are uploaded. */
export function QueuedMessageEditor({
  input,
  disabled,
  unavailable = false,
  uploadAttachment,
  onSave,
  onCancel,
}: {
  readonly input: string;
  readonly disabled: boolean;
  readonly unavailable?: boolean;
  readonly uploadAttachment?: UploadAttachment;
  readonly onSave: (input: string) => Promise<void>;
  readonly onCancel: () => void;
}) {
  const [original] = useState(() => splitAttachmentMessage(input));
  const [text, setText] = useState(original?.text ?? input);
  const [existing, setExisting] = useState(original?.files ?? []);
  const [files, setFiles] = useState<readonly DraftAttachment[]>([]);
  const mutation = useQueuedMessageMutation(onSave);
  const saving = mutation.isPending;
  const [error, setError] = useState<string>();
  const [copied, setCopied] = useState(false);
  const submitting = useRef(false);
  const composing = useRef(false);
  const label = useId();
  const exiting = usePresenceExiting();
  const localLocked = saving || exiting;
  const locked = disabled || localLocked;
  const remaining = attachmentLimit - existing.length;
  const setAttachments = useCallback(
    (update: SetStateAction<readonly DraftAttachment[]>) => {
      setFiles((current) => {
        const next = typeof update === 'function' ? update(current) : update;
        return next.length <= remaining ? next : current;
      });
    },
    [remaining],
  );
  const attachments = useComposerAttachments(
    { content: text, setContent: setText, attachments: files, setAttachments },
    uploadAttachment,
    !locked,
  );

  const add = (incoming: readonly File[]) => {
    if (locked || unavailable) return;
    if (existing.length + attachments.items.length + incoming.length > attachmentLimit) {
      setError(`Attach up to ${String(attachmentLimit)} files per message.`);
      return;
    }
    setError(undefined);
    attachments.add(incoming);
  };
  function draftMessage() {
    const added = attachments.items.map(toMessageAttachment).filter((entry) => entry !== undefined);
    const manifest = [...existing, ...added];
    return manifest.length
      ? `${text.trim() || attachmentOnlyPrompt}${attachmentMarker}${JSON.stringify(manifest, null, 2)}`
      : text.trim();
  }
  async function copy() {
    if (localLocked) return;
    setError(undefined);
    try {
      await navigator.clipboard.writeText(draftMessage());
      setCopied(true);
    } catch {
      setError('The draft could not be copied. It is still kept here; try again.');
    }
  }
  async function save() {
    if (unavailable || locked || submitting.current || attachments.blocked) return;
    const content = draftMessage();
    if (!content) return;
    submitting.current = true;
    setError(undefined);
    try {
      await mutation.mutateAsync(content);
    } catch (cause) {
      setError(
        cause instanceof Error
          ? cause.message
          : 'The update could not be confirmed. Your edit is kept here.',
      );
    } finally {
      submitting.current = false;
    }
  }
  const form = useRef<HTMLFormElement>(null);
  useLayoutEffect(() => {
    form.current?.scrollIntoView?.({ block: 'nearest', inline: 'nearest' });
  }, []);

  return (
    <form
      ref={form}
      className={`queued-message-editor ${styles.editor}`}
      aria-label={unavailable ? 'Retained message draft' : 'Edit queued message'}
      onSubmit={(event) => {
        event.preventDefault();
        void save();
      }}
      onPaste={(event) => {
        const incoming = transferredFiles(event.clipboardData);
        if (incoming.length) {
          event.preventDefault();
          add(incoming);
        }
      }}
      onDragOver={(event) => {
        if (Array.from(event.dataTransfer.types).includes('Files')) {
          event.preventDefault();
          event.dataTransfer.dropEffect =
            unavailable || locked || !uploadAttachment ? 'none' : 'copy';
        }
      }}
      onDrop={(event) => {
        const incoming = transferredFiles(event.dataTransfer);
        if (incoming.length) {
          event.preventDefault();
          add(incoming);
        }
      }}
    >
      <label className="sr-only" htmlFor={label}>
        {unavailable ? 'Retained draft' : 'Queued message'}
      </label>
      <div className={`${sizing.insetPanel} ${styles.draftPanel}`}>
        <textarea
          className={sizing.endInset}
          autoFocus
          id={label}
          value={text}
          rows={3}
          disabled={unavailable ? localLocked : locked}
          readOnly={unavailable}
          onChange={(event) => setText(event.target.value)}
          onFocus={(event) =>
            event.currentTarget.parentElement?.scrollIntoView?.({
              block: 'nearest',
              inline: 'nearest',
            })
          }
          onCompositionStart={() => {
            composing.current = true;
          }}
          onCompositionEnd={() => {
            composing.current = false;
          }}
          onBlur={() => {
            composing.current = false;
          }}
          onKeyDown={(event) => {
            if (
              composing.current ||
              event.nativeEvent.isComposing ||
              event.nativeEvent.keyCode === 229
            )
              return;
            if (event.key === 'Escape' && !(unavailable ? localLocked : locked)) {
              event.preventDefault();
              event.stopPropagation();
              onCancel();
            }
            if (event.key === 'Enter' && (event.metaKey || event.ctrlKey)) {
              event.preventDefault();
              void save();
            }
          }}
        />
      </div>
      {existing.length ? (
        <ul className="queued-message-editor__files" aria-label="Saved attachments">
          {existing.map((file, index) => (
            <li key={`${String(index)}:${file.path}`}>
              <IconPaperclipOutline16 />
              <span title={file.path}>{file.name}</span>
              <small>Uploaded</small>
              <Button
                size="sm"
                icon={<IconCloseOutline16 />}
                aria-label={`Remove ${file.name}`}
                disabled={locked || unavailable}
                onClick={() =>
                  setExisting((current) => current.filter((_, position) => position !== index))
                }
              />
            </li>
          ))}
        </ul>
      ) : null}
      <ComposerAttachments
        {...attachments}
        error={attachments.error}
        enabled={!locked && !unavailable && uploadAttachment !== undefined}
        locked={locked || unavailable}
      />
      {unavailable ? (
        <AsyncStatus
          className="queued-messages__error"
          kind="refresh"
          message={`This message is no longer queued and cannot be edited. Your draft and attachments are kept here. Copy the draft before dismissing it.${attachments.blocked ? ' Unfinished uploads are not included when copying.' : ''}${copied ? ' Draft copied.' : ''}`}
        />
      ) : null}
      {error ? (
        <p className="queued-messages__error" role="alert">
          {error}
        </p>
      ) : null}
      <div className="queued-message-editor__actions">
        {uploadAttachment && !unavailable ? (
          <ComposerAttachmentPicker enabled={!locked} locked={locked} add={add} />
        ) : null}
        {unavailable ? (
          <>
            {attachments.items
              .filter((item) => item.status === 'error')
              .map((item) => (
                <Button
                  key={item.key}
                  size="sm"
                  disabled={locked}
                  onClick={() => attachments.retry(item.key)}
                >
                  Retry {describeAttachment(item).name}
                </Button>
              ))}
            <Button size="sm" disabled={localLocked} onClick={() => void copy()}>
              Copy draft
            </Button>
            <Button size="sm" disabled={localLocked} onClick={onCancel}>
              Dismiss
            </Button>
          </>
        ) : (
          <div className={styles.editButtons}>
            <Button size="sm" disabled={locked} onClick={onCancel}>
              Cancel
            </Button>
            <Button
              size="sm"
              variant="primary"
              type="submit"
              disabled={
                locked ||
                attachments.blocked ||
                (!text.trim() && existing.length + attachments.items.length === 0)
              }
            >
              {saving ? 'Saving…' : 'Save'}
            </Button>
          </div>
        )}
      </div>
    </form>
  );
}
