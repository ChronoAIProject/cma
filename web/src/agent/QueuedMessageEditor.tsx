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
  const discardUnchanged =
    unavailable &&
    text === (original?.text ?? input) &&
    existing.length === (original?.files.length ?? 0) &&
    existing.every((file, index) => file === original?.files[index]) &&
    files.length === 0;
  useLayoutEffect(() => {
    if (discardUnchanged) onCancel();
  }, [discardUnchanged, onCancel]);

  const add = (incoming: readonly File[]) => {
    if (locked || unavailable) return;
    if (existing.length + attachments.items.length + incoming.length > attachmentLimit) {
      setError(`Attach up to ${String(attachmentLimit)} files per message.`);
      return;
    }
    setError(undefined);
    attachments.add(incoming);
  };
  function draftMessage(content: string) {
    const added = attachments.items.map(toMessageAttachment).filter((entry) => entry !== undefined);
    const manifest = [...existing, ...added];
    return manifest.length
      ? `${content || attachmentOnlyPrompt}${attachmentMarker}${JSON.stringify(manifest, null, 2)}`
      : content;
  }
  async function copy() {
    if (exiting) return;
    setError(undefined);
    try {
      await navigator.clipboard.writeText(draftMessage(text));
      setCopied(true);
    } catch {
      setError('The draft could not be copied. It is still kept here; try again.');
    }
  }
  async function save() {
    if (unavailable || locked || submitting.current || attachments.blocked) return;
    const content = draftMessage(text.trim());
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

  if (unavailable && !discardUnchanged) {
    return (
      <div
        className={`${styles.editor} ${styles.retainedCard}`}
        onFocus={(event) =>
          event.currentTarget.scrollIntoView?.({ block: 'nearest', inline: 'nearest' })
        }
      >
        <div className={styles.retainedHeader}>
          <AsyncStatus as="span" live="polite">
            Draft retained
          </AsyncStatus>
          <div className={styles.retainedActions}>
            <Button
              size="sm"
              disabled={exiting}
              onClick={() => void copy()}
              aria-label="Copy draft"
            >
              Copy
            </Button>
            <Button size="sm" disabled={exiting} onClick={onCancel}>
              Dismiss
            </Button>
          </div>
        </div>
        <div
          className={styles.retainedPreview}
          role="region"
          aria-label="Retained draft"
          tabIndex={0}
        >
          <p>{text}</p>
          {existing.length || attachments.items.length ? (
            <ul aria-label="Attachments">
              {existing.map((file, index) => (
                <li key={`${String(index)}:${file.path}`}>{file.name}</li>
              ))}
              {attachments.items.map((item) => {
                const { name } = describeAttachment(item);
                return (
                  <li key={item.key}>
                    {name}
                    {item.status === 'ready' ? ' · Ready' : null}
                    {item.status === 'error' && !locked ? (
                      <Button size="sm" onClick={() => attachments.retry(item.key)}>
                        Retry {name}
                      </Button>
                    ) : null}
                  </li>
                );
              })}
            </ul>
          ) : null}
          {attachments.blocked ? <p>Unfinished uploads are not included when copying.</p> : null}
        </div>
        {copied ? (
          <AsyncStatus className="sr-only" kind="complete" message="Draft copied." />
        ) : null}
        {error ? (
          <p role="alert" className="sr-only">
            {error}
          </p>
        ) : null}
      </div>
    );
  }

  return (
    <form
      ref={form}
      className={`queued-message-editor ${styles.editor}`}
      aria-label="Edit queued message"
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
          event.dataTransfer.dropEffect = locked || !uploadAttachment ? 'none' : 'copy';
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
        Queued message
      </label>
      <div className={`${sizing.insetPanel} ${styles.draftPanel}`}>
        <textarea
          className={sizing.endInset}
          autoFocus
          id={label}
          value={text}
          rows={3}
          disabled={locked}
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
            if (event.key === 'Escape' && !locked) {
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
                disabled={locked}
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
        enabled={!locked && uploadAttachment !== undefined}
        locked={locked}
      />
      {error ? (
        <p className="queued-messages__error" role="alert">
          {error}
        </p>
      ) : null}
      <div className="queued-message-editor__actions">
        {uploadAttachment ? (
          <ComposerAttachmentPicker enabled={!locked} locked={locked} add={add} />
        ) : null}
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
      </div>
    </form>
  );
}
