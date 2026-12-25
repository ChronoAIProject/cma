import { useQueuedMessageMutation } from '../data/queuedMessageMutation';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
import { AsyncStatus } from '../ui/AsyncStatus';
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { Button } from '../ui/Button';
import { Presence } from '../ui/Presence';
import { presentUserMessage, type UploadAttachment } from './attachments';
import { IconCloseOutline16 } from '../ui/icons';
import { QueuedMessageEditor } from './QueuedMessageEditor';
import { REPEAT_UNSAVED } from './live';
import { UserMessage } from './UserMessage';
import { restoreComposerFocus } from './queueFocus';
import { retrySentence } from '../vocabulary/limits';
import { useRetryCooldown } from '../ui/useRetryCooldown';
import styles from './QueuedMessageEditor.module.css';
import './QueuedMessages.css';
import timeline from './TurnLayout.module.css';

export const queuedInputFeedback = {
  edit: {
    label: {
      open: 'Edit awaiting confirmation',
      refused: 'Unapplied edit',
      unknown: 'Unconfirmed edit',
    },
    uncertain: "We couldn't confirm that this message was edited.",
    refused: 'This edit was not applied.',
    late: 'The queued message changed before this edit could be applied. Copy your draft to use it again.',
    unknown: 'We can’t tell whether this edit was applied.',
    compare: 'Compare it with the message.',
    changedSince: 'This message has changed since your edit. Compare the two before you try again.',
    notTaken: 'This message can’t be edited any more. Your text is kept here.',
    retry: 'Retry edit',
    retrying: 'Retrying edit…',
    description: 'Retry the saved edit.',
  },
  remove: {
    uncertain: "We couldn't confirm that this message was removed. It may still be sent.",
    refused: 'This message was not removed. It may still be sent.',
    late: 'This message was not removed, because it has changed or no longer waits. Check it before you try again.',
    unsaved:
      'This message was not removed, because this browser can’t save it. It may still be sent.',
    retry: 'Retry removal',
    retrying: 'Retrying removal…',
    description: 'Retry the saved removal.',
  },
} as const;

export interface QueuedMessageItem {
  readonly responseId: string;
  readonly commandId: string;
  readonly revision: number;
  readonly input: string;
  /** What has to happen before it can run, besides the messages before it. */
  readonly waitsFor?: string;
  /** What there is to say about it instead of "Queued". */
  readonly notice?: { readonly status: string; readonly canRefresh: boolean };
  readonly busy?: boolean;
  /** The server takes no new change of it. The one without an answer can still be repeated. */
  readonly locked?: boolean;
  /** What became of the last removal. */
  readonly error?: string;
  /** The last edit or removal has no answer. */
  readonly needsRecovery?: boolean;
  /** Whether that one, or an edit that was refused, can go out once more. */
  readonly canRepeat?: boolean;
  /** The server wants no other request before. */
  readonly retryAt?: number;
  /** Why the last edit was refused, or why its answer is missing. */
  readonly reason?: string;
  /** The text of an edit that is on its way, has no answer, or was refused. */
  readonly pendingEdit?: string;
  /** It was refused for a reason that is not about the message, so it can go out anew. */
  readonly refusedEdit?: boolean;
  readonly editBlocked?: boolean;
}
interface QueueActions {
  readonly disabled?: boolean;
  readonly onEdit: (item: QueuedMessageItem, input: string) => Promise<void>;
  readonly onRemove: (item: QueuedMessageItem) => Promise<void>;
  readonly onRecover?: (item: QueuedMessageItem) => Promise<void>;
  readonly onDismissEdit?: (item: QueuedMessageItem) => void;
  /** Puts away what became of the last removal, together with the time that it had to wait. */
  readonly onDismissRemoval?: (item: QueuedMessageItem) => void;
  readonly onRefresh?: (item: QueuedMessageItem) => Promise<void>;
  readonly uploadAttachment?: UploadAttachment;
}
/** `saving`: nobody sees it, but its text comes back if the press was not taken or not saved. */
type EditorState = 'open' | 'saving';
/** The response is not known before the list has named the message. */
const keyOf = (item: QueuedMessageItem) => item.commandId;
const savedEditOf = ({ busy, needsRecovery, refusedEdit, pendingEdit }: QueuedMessageItem) =>
  busy || needsRecovery || refusedEdit ? pendingEdit : undefined;
function retainExitingRows(
  previous: readonly QueuedMessageItem[],
  items: readonly QueuedMessageItem[],
) {
  const rows = [...items];
  previous.forEach((item, index) => {
    if (items.some((current) => keyOf(current) === keyOf(item))) return;
    const next = previous
      .slice(index + 1)
      .find((entry) => items.some((current) => keyOf(current) === keyOf(entry)));
    const position = next ? rows.findIndex((entry) => keyOf(entry) === keyOf(next)) : rows.length;
    rows.splice(position, 0, item);
  });
  return rows;
}

export function QueuedMessages({
  items,
  onEditing,
  ...actions
}: QueueActions & {
  readonly items: readonly QueuedMessageItem[];
  /** Whether somebody changes one of them right now. */
  readonly onEditing?: (editing: boolean) => void;
}) {
  // Keep removed rows for Presence's inert exit frame; stable keys retain other drafts.
  const [stored, setStored] = useState({ source: items, rows: items });
  const [editors, setEditors] = useState<ReadonlyMap<string, EditorState>>(new Map());
  const retainEditor = useCallback((key: string, state?: EditorState) => {
    setEditors((previous) => {
      const next = new Map(previous);
      if (state) next.set(key, state);
      else next.delete(key);
      return next;
    });
  }, []);
  const editing = editors.size > 0;
  useLayoutEffect(() => {
    onEditing?.(editing);
  }, [onEditing, editing]);
  const current = new Map(items.map((item) => [keyOf(item), item]));
  const isRetained = (item: QueuedMessageItem) =>
    editors.get(keyOf(item)) === 'open' && !current.has(keyOf(item));
  const retained = stored.rows.filter(isRetained);
  const recoveringEdit = items.some((item) => savedEditOf(item) !== undefined);
  if (stored.source !== items) {
    setStored({
      source: items,
      rows: retainExitingRows(stored.rows, items),
    });
    const active = [...editors].filter(([key]) => !current.get(key)?.editBlocked);
    if (active.length < editors.size) setEditors(new Map(active));
  }
  useEffect(() => {
    const timer = window.setTimeout(
      () =>
        setStored((previous) =>
          previous.rows.some(
            (item) =>
              !editors.has(keyOf(item)) && !items.some((current) => keyOf(current) === keyOf(item)),
          )
            ? {
                source: items,
                rows: previous.rows.filter(
                  (item) =>
                    editors.has(keyOf(item)) ||
                    items.some((current) => keyOf(current) === keyOf(item)),
                ),
              }
            : previous,
        ),
      200,
    );
    return () => window.clearTimeout(timer);
  }, [items, editors]);
  return (
    <Presence>
      {items.length || editing ? (
        <section
          hidden={items.length + retained.length === 0}
          className={`queued-messages ${timeline.queuedMessages}${editing ? ` ${styles.editingQueue}` : ''}${retained.length ? ` ${styles.retainedQueue}` : ''}${recoveringEdit ? ` ${styles.pendingEditQueue} ${timeline.pendingQueuedEdit}` : ''}`}
          aria-label={items.length ? 'Queued messages' : 'Retained drafts'}
        >
          <h3 className="sr-only">
            {items.length ? 'Queued' : 'Retained drafts'}{' '}
            <span>{items.length || retained.length}</span>
          </h3>
          <ol className="queued-messages__list">
            {stored.rows.map((item) => (
              <Presence key={keyOf(item)}>
                {current.has(keyOf(item)) || editors.has(keyOf(item)) ? (
                  <li
                    className="queued-messages__item"
                    hidden={!current.has(keyOf(item)) && !isRetained(item)}
                  >
                    <QueueRow
                      {...actions}
                      item={current.get(keyOf(item)) ?? item}
                      unavailable={!current.has(keyOf(item))}
                      position={
                        (current.has(keyOf(item)) ? items : retained).findIndex(
                          (entry) => keyOf(entry) === keyOf(item),
                        ) + 1
                      }
                      saving={editors.get(keyOf(item)) === 'saving'}
                      onEditor={(state) => retainEditor(keyOf(item), state)}
                    />
                  </li>
                ) : null}
              </Presence>
            ))}
          </ol>
        </section>
      ) : null}
    </Presence>
  );
}

function QueueRow({
  item,
  position,
  unavailable,
  saving,
  onEditor,
  disabled = false,
  onEdit,
  onRemove,
  onRecover,
  onDismissEdit,
  onDismissRemoval,
  onRefresh,
  uploadAttachment,
}: QueueActions & {
  readonly item: QueuedMessageItem;
  readonly position: number;
  readonly unavailable: boolean;
  readonly saving: boolean;
  readonly onEditor: (state?: EditorState) => void;
}) {
  const [editing, setEditing] = useState<QueuedMessageItem>();
  const [editSequence, setEditSequence] = useState(0);
  const [error, setError] = useState<string>();
  const active = useRef(false);
  const available = useRef(!unavailable);
  useLayoutEffect(() => {
    available.current = !unavailable;
  }, [unavailable]);
  const row = useRef<HTMLElement>(null);
  const opener = useRef<HTMLDivElement>(null);
  const pendingEdit = unavailable ? undefined : savedEditOf(item);
  const compact = pendingEdit !== undefined;
  const editBlocked = !unavailable && item.editBlocked === true;
  const editor = editBlocked ? undefined : editing;
  const visibleEditor = compact || saving ? undefined : editor;
  if (editBlocked && editing !== undefined) setEditing(undefined);
  const { itemRef } = useFocusRecovery({
    rootRef: row,
    keys: visibleEditor ? ['editor'] : [],
    fallbackRef: visibleEditor || compact || editBlocked ? row : opener,
  });
  const working = useQueuedMessageMutation(async (action: NonNullable<typeof onRemove>) =>
    action(item),
  );
  const busy = disabled || (!unavailable && item.busy === true) || working.isPending;
  const closed = item.needsRecovery === true || item.locked === true;
  const locked = busy || saving || closed || unavailable;
  const editLocked = locked || editBlocked;
  const close = () => {
    setEditing(undefined);
    onEditor();
  };
  const closeUnavailable = () => {
    restoreComposerFocus(row.current);
    close();
  };
  const edit = () => {
    if (!editLocked) {
      setError(undefined);
      setEditSequence((sequence) => sequence + 1);
      setEditing(item);
      onEditor('open');
    }
  };
  const canRecover = (item.needsRecovery || compact) && onRecover;
  const waits = useRetryCooldown(item.retryAt);
  const recovery = queuedInputFeedback[item.pendingEdit === undefined ? 'remove' : 'edit'];
  const known = [
    item.error,
    item.refusedEdit && queuedInputFeedback.edit.refused,
    item.needsRecovery && recovery.uncertain,
    item.reason,
  ]
    .filter(Boolean)
    .join(' ');
  const time = waits && known ? retrySentence(item.retryAt) : '';
  const feedback = error ?? (known.includes(time) ? known : `${known} ${time}`);
  async function run(kind: 'remove' | 'recover') {
    if (unavailable || active.current || busy || (kind === 'remove' && locked)) return;
    const action = kind === 'remove' ? onRemove : onRecover;
    if (!action) return;
    active.current = true;
    setError(undefined);
    try {
      await working.mutateAsync(action);
      if (kind === 'recover' && available.current) close();
    } catch {
      // Whatever the server says comes in the item. This press never left, and it was not saved.
      setError(kind === 'remove' ? queuedInputFeedback.remove.unsaved : REPEAT_UNSAVED);
    } finally {
      active.current = false;
    }
  }
  const recoveryActions = (
    <>
      {canRecover ? (
        <Button
          size="sm"
          disabled={busy || waits || item.canRepeat === false}
          title={recovery.description}
          onClick={() => void run('recover')}
        >
          {working.isPending && working.variables === onRecover
            ? recovery.retrying
            : recovery.retry}
        </Button>
      ) : null}
      {item.notice && onRefresh && !unavailable ? (
        <Button size="sm" disabled={!item.notice.canRefresh} onClick={() => void onRefresh(item)}>
          Refresh status
        </Button>
      ) : null}
    </>
  );
  return (
    <article
      ref={row}
      tabIndex={-1}
      className={`queued-message${compact ? ` ${styles.pendingEditCard}` : ''}`}
      aria-label={`${unavailable ? 'Retained message draft' : 'Queued message'} ${String(position)}`}
    >
      <div
        className={`queued-message__body${compact ? ` ${styles.pendingEditBody}` : ''}${compact && item.refusedEdit ? ` ${styles.refusedEditBody}` : ''}`}
      >
        {!unavailable ? (
          <>
            <div className="queued-message__heading">
              {item.notice ? (
                <AsyncStatus
                  as="span"
                  className="queued-message__status"
                  kind="refresh"
                  message={item.notice.status}
                />
              ) : (
                <span className="queued-message__status">Queued ·</span>
              )}
              {item.notice || item.waitsFor === undefined ? null : (
                <AsyncStatus
                  as="span"
                  className="queued-message__status"
                  kind="refresh"
                  message={item.waitsFor}
                />
              )}
            </div>
            <div
              className={`queued-message__content${compact ? ` ${styles.pendingEditOriginal}` : ''}`}
              ref={opener}
              role="button"
              tabIndex={editLocked ? -1 : 0}
              aria-disabled={editLocked}
              aria-label="Edit queued message content"
              hidden={visibleEditor !== undefined}
              onClick={edit}
              onKeyDown={(event) => {
                if (event.key === 'Enter' || event.key === ' ') {
                  event.preventDefault();
                  edit();
                }
              }}
            >
              <UserMessage message={presentUserMessage(item.input)} />
            </div>
          </>
        ) : null}
        <Presence>
          {editor ? (
            <div
              className="queued-message__editor-frame"
              ref={itemRef('editor')}
              hidden={visibleEditor === undefined}
            >
              <QueuedMessageEditor
                key={editSequence}
                input={editor.input}
                disabled={busy || (!unavailable && closed)}
                unavailable={unavailable}
                uploadAttachment={uploadAttachment}
                onCancel={unavailable ? closeUnavailable : close}
                onSave={async (input) => {
                  if (unavailable) throw new Error('This message is no longer queued.');
                  onEditor('saving');
                  try {
                    await onEdit(editor, input);
                  } catch (cause) {
                    onEditor('open');
                    throw cause;
                  }
                  close();
                }}
              />
            </div>
          ) : null}
        </Presence>
        {pendingEdit !== undefined ? (
          <SavedQueuedEdit
            key={pendingEdit}
            text={pendingEdit}
            label={queuedInputFeedback.edit.label[item.refusedEdit ? 'refused' : 'open']}
            description={`The edit is saved in this browser.${item.refusedEdit ? '' : ' It has not been confirmed.'}`}
            actions={recoveryActions}
            onDismiss={item.refusedEdit && onDismissEdit ? () => onDismissEdit(item) : undefined}
          />
        ) : null}
        {!unavailable && (compact ? item.refusedEdit : !visibleEditor || canRecover) ? (
          <div className={`queued-message__actions ${styles.messageActions}`}>
            {item.error && onDismissRemoval ? (
              <Button size="sm" onClick={() => onDismissRemoval(item)}>
                Dismiss
              </Button>
            ) : null}
            {visibleEditor || item.notice ? null : (
              <Button
                size="sm"
                icon={<IconCloseOutline16 />}
                aria-label={`Remove queued message ${position}`}
                title="Remove queued message"
                disabled={locked || waits}
                onClick={() => void run('remove')}
              />
            )}
            {compact ? null : recoveryActions}
          </div>
        ) : null}
        {!unavailable && feedback ? (
          <p
            className={
              compact && !waits && feedback === queuedInputFeedback.edit.uncertain
                ? 'sr-only'
                : 'queued-messages__error'
            }
            role="alert"
          >
            {feedback}
          </p>
        ) : null}
      </div>
    </article>
  );
}

export function UnappliedQueuedEdits({
  drafts,
  onDismiss,
}: {
  readonly drafts: readonly {
    readonly key: string;
    readonly text: string;
    readonly label?: string;
    readonly description?: string;
    /** Its answer is still missing, so nobody can put it away. */
    readonly open?: boolean;
  }[];
  readonly onDismiss?: (key: string) => void;
}) {
  if (!drafts.length) return null;
  const { edit } = queuedInputFeedback;
  return (
    <section className={timeline.unappliedQueuedEdits} aria-label="Unapplied queued edits">
      {drafts.map(({ key, text, label = edit.label.refused, description = edit.late, open }) => (
        <SavedQueuedEdit
          key={key}
          text={text}
          label={label}
          description={description}
          onDismiss={open ? undefined : onDismiss && (() => onDismiss(key))}
        />
      ))}
    </section>
  );
}

function SavedQueuedEdit({
  text,
  label,
  description,
  onDismiss,
  actions,
}: {
  readonly text: string;
  readonly label: string;
  readonly description: string;
  readonly onDismiss?: () => void;
  readonly actions?: ReactNode;
}) {
  const [copy, setCopy] = useState<'idle' | 'copying' | 'copied' | 'failed'>('idle');
  const [dismissFailed, setDismissFailed] = useState(false);
  const copyButton = (
    <Button
      size="sm"
      disabled={copy === 'copying'}
      onClick={async () => {
        setCopy('copying');
        try {
          await navigator.clipboard.writeText(text);
          setCopy('copied');
        } catch {
          setCopy('failed');
        }
      }}
    >
      Copy edit
    </Button>
  );
  const dismissButton = onDismiss ? (
    <Button
      size="sm"
      onClick={() => {
        try {
          onDismiss();
        } catch {
          setDismissFailed(true);
        }
      }}
    >
      Dismiss draft
    </Button>
  ) : null;
  return (
    <div
      className={`queued-message__editor-frame queued-message-editor${actions ? ` ${styles.pendingEditEditor}` : ''}`}
    >
      <label>
        {label}
        <textarea readOnly value={text} rows={actions ? 2 : 3} />
      </label>
      <p className={actions ? 'sr-only' : undefined}>{description}</p>
      {actions ? (
        <div className={`queued-message__actions ${styles.pendingEditActions}`}>
          {copyButton}
          {actions}
          {dismissButton}
        </div>
      ) : (
        <>
          {copyButton}
          {dismissButton}
        </>
      )}
      {copy === 'copied' ? <AsyncStatus kind="complete" message="Edit copied." /> : null}
      {copy === 'failed' ? (
        <AsyncStatus
          kind="refresh"
          message="Copy was unavailable. Select and copy the edit above."
        />
      ) : null}
      {dismissFailed ? (
        <AsyncStatus kind="refresh" message="The draft could not be dismissed." />
      ) : null}
    </div>
  );
}
