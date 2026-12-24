import { useQueuedMessageMutation } from '../data/queuedMessageMutation';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
import { AsyncStatus } from '../ui/AsyncStatus';
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { Button } from '../ui/Button';
import { Presence } from '../ui/Presence';
import { presentUserMessage, type UploadAttachment } from './attachments';
import { IconCloseOutline16 } from '../ui/icons';
import { QueuedMessageEditor } from './QueuedMessageEditor';
import { UserMessage } from './UserMessage';
import { restoreComposerFocus } from './queueFocus';
import { retrySentence } from '../vocabulary/limits';
import { useRetryCooldown } from '../ui/useRetryCooldown';
import styles from './QueuedMessageEditor.module.css';
import './QueuedMessages.css';
import timeline from './TurnLayout.module.css';

export const queuedInputFeedback = {
  edit: {
    uncertain: "We couldn't confirm that this message was edited.",
    notTaken: 'This message can’t be edited any more. Your text is kept here.',
    retry: 'Retry edit',
    retrying: 'Retrying edit…',
    description: 'Retry the saved edit.',
  },
  remove: {
    uncertain: "We couldn't confirm that this message was removed. It may still be sent.",
    refused: 'This message was not removed. It may still be sent.',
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
  readonly busy?: boolean;
  readonly error?: string;
  /** The last edit or removal has no answer. */
  readonly needsRecovery?: boolean;
  /** The server wants no other request before. */
  readonly retryAt?: number;
  readonly pendingEdit?: string;
  readonly editBlocked?: boolean;
}
interface QueueActions {
  readonly disabled?: boolean;
  readonly onEdit: (item: QueuedMessageItem, input: string) => Promise<void>;
  readonly onRemove: (item: QueuedMessageItem) => Promise<void>;
  readonly onRecover?: (item: QueuedMessageItem) => Promise<void>;
  readonly uploadAttachment?: UploadAttachment;
}
const keyOf = (item: QueuedMessageItem) => `${item.responseId}:${item.commandId}`;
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
  const [editingKeys, setEditingKeys] = useState<ReadonlySet<string>>(new Set());
  const retainEditor = useCallback((key: string, editing: boolean) => {
    setEditingKeys((previous) => {
      const next = new Set(previous);
      if (editing) next.add(key);
      else next.delete(key);
      return next;
    });
  }, []);
  const editing = editingKeys.size > 0;
  useLayoutEffect(() => {
    onEditing?.(editing);
  }, [onEditing, editing]);
  const current = new Map(items.map((item) => [keyOf(item), item]));
  const retained = stored.rows.filter(
    (item) => editingKeys.has(keyOf(item)) && !current.has(keyOf(item)),
  );
  const recoveringEdit = items.some((item) => item.needsRecovery && item.pendingEdit !== undefined);
  if (stored.source !== items) {
    setStored({
      source: items,
      rows: retainExitingRows(stored.rows, items),
    });
    const activeEditors = [...editingKeys].filter((key) => !current.get(key)?.editBlocked);
    if (activeEditors.length < editingKeys.size) setEditingKeys(new Set(activeEditors));
  }
  useEffect(() => {
    const timer = window.setTimeout(
      () =>
        setStored((previous) =>
          previous.rows.some(
            (item) =>
              !editingKeys.has(keyOf(item)) &&
              !items.some((current) => keyOf(current) === keyOf(item)),
          )
            ? {
                source: items,
                rows: previous.rows.filter(
                  (item) =>
                    editingKeys.has(keyOf(item)) ||
                    items.some((current) => keyOf(current) === keyOf(item)),
                ),
              }
            : previous,
        ),
      200,
    );
    return () => window.clearTimeout(timer);
  }, [items, editingKeys]);
  return (
    <Presence>
      {items.length || retained.length ? (
        <section
          className={`queued-messages ${timeline.queuedMessages}${editingKeys.size ? ` ${styles.editingQueue}` : ''}${retained.length ? ` ${styles.retainedQueue}` : ''}${recoveringEdit ? ` ${styles.pendingEditQueue} ${timeline.pendingQueuedEdit}` : ''}`}
          aria-label={items.length ? 'Queued messages' : 'Retained drafts'}
        >
          <h3 className="sr-only">
            {items.length ? 'Queued' : 'Retained drafts'}{' '}
            <span>{items.length || retained.length}</span>
          </h3>
          <ol className="queued-messages__list">
            {stored.rows.map((item) => (
              <Presence key={keyOf(item)}>
                {current.has(keyOf(item)) || editingKeys.has(keyOf(item)) ? (
                  <li className="queued-messages__item">
                    <QueueRow
                      {...actions}
                      item={current.get(keyOf(item)) ?? item}
                      unavailable={!current.has(keyOf(item))}
                      position={
                        (current.has(keyOf(item)) ? items : retained).findIndex(
                          (entry) => keyOf(entry) === keyOf(item),
                        ) + 1
                      }
                      onEditingChange={(editing) => retainEditor(keyOf(item), editing)}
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
  onEditingChange,
  disabled = false,
  onEdit,
  onRemove,
  onRecover,
  uploadAttachment,
}: QueueActions & {
  readonly item: QueuedMessageItem;
  readonly position: number;
  readonly unavailable: boolean;
  readonly onEditingChange: (editing: boolean) => void;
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
  const pendingEdit = !unavailable && item.needsRecovery ? item.pendingEdit : undefined;
  const compact = pendingEdit !== undefined;
  const editBlocked = !unavailable && item.editBlocked === true;
  const visibleEditor = compact || editBlocked ? undefined : editing;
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
  const locked = busy || item.needsRecovery === true || unavailable;
  const editLocked = locked || editBlocked;
  const close = () => {
    setEditing(undefined);
    onEditingChange(false);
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
      onEditingChange(true);
    }
  };
  const canRecover = item.needsRecovery && onRecover;
  const waits = useRetryCooldown(item.retryAt);
  const recovery = queuedInputFeedback[item.pendingEdit === undefined ? 'remove' : 'edit'];
  const feedback =
    error ??
    item.error ??
    (!unavailable && item.needsRecovery
      ? [recovery.uncertain, waits ? retrySentence(item.retryAt) : undefined]
          .filter(Boolean)
          .join(' ')
      : undefined);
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
      setError(kind === 'remove' ? queuedInputFeedback.remove.refused : recovery.uncertain);
    } finally {
      active.current = false;
    }
  }
  const recoveryActions = (
    <>
      {canRecover ? (
        <Button
          size="sm"
          disabled={busy || waits}
          title={recovery.description}
          onClick={() => void run('recover')}
        >
          {working.isPending && working.variables === onRecover
            ? recovery.retrying
            : recovery.retry}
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
      <div className={`queued-message__body${compact ? ` ${styles.pendingEditBody}` : ''}`}>
        {!unavailable ? (
          <>
            <div className="queued-message__heading">
              <span className="queued-message__status">Queued ·</span>
              {item.waitsFor === undefined ? null : (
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
          {visibleEditor ? (
            <div className="queued-message__editor-frame" ref={itemRef('editor')}>
              <QueuedMessageEditor
                key={editSequence}
                input={visibleEditor.input}
                disabled={busy || (!unavailable && item.needsRecovery === true)}
                unavailable={unavailable}
                uploadAttachment={uploadAttachment}
                onCancel={unavailable ? closeUnavailable : close}
                onSave={async (input) => {
                  if (unavailable) throw new Error('This message is no longer queued.');
                  await onEdit(visibleEditor, input);
                  if (available.current) close();
                }}
              />
            </div>
          ) : null}
        </Presence>
        {pendingEdit !== undefined ? (
          <PendingQueuedEdit key={pendingEdit} text={pendingEdit} actions={recoveryActions} />
        ) : null}
        {!unavailable && !compact && (!visibleEditor || canRecover) ? (
          <div className="queued-message__actions">
            {visibleEditor ? null : (
              <Button
                size="sm"
                icon={<IconCloseOutline16 />}
                aria-label={`Remove queued message ${position}`}
                title="Remove queued message"
                disabled={locked}
                onClick={() => void run('remove')}
              />
            )}
            {recoveryActions}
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

function PendingQueuedEdit({
  text,
  actions,
}: {
  readonly text: string;
  readonly actions?: ReactNode;
}) {
  return (
    <SavedQueuedEdit
      text={text}
      label="Edit awaiting confirmation"
      description="The edit is saved in this browser. It has not been confirmed."
      actions={actions}
    />
  );
}

export function UnappliedQueuedEdits({
  drafts,
  onDismiss,
}: {
  readonly drafts: readonly { readonly key: string; readonly text: string }[];
  readonly onDismiss?: (key: string) => void;
}) {
  if (!drafts.length) return null;
  return (
    <section className={timeline.unappliedQueuedEdits} aria-label="Unapplied queued edits">
      {drafts.map(({ key, text }) => (
        <SavedQueuedEdit
          key={key}
          text={text}
          label="Unapplied edit"
          description="The queued message changed before this edit could be applied. Copy your draft to use it again."
          onDismiss={onDismiss && (() => onDismiss(key))}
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
        </div>
      ) : (
        copyButton
      )}
      {onDismiss ? (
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
      ) : null}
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
