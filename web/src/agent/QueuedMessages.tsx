import { ApiError } from '@cma/client';
import { useQueuedMessageMutation } from '../data/queuedMessageMutation';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
import { AsyncStatus } from '../ui/AsyncStatus';
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { Button } from '../ui/Button';
import { Presence } from '../ui/Presence';
import { presentUserMessage, type UploadAttachment } from './attachments';
import type { MessageUser } from './MessageIdentity';
import { IconCloseOutline16 } from '../ui/icons';
import { QueuedMessageEditor } from './QueuedMessageEditor';
import { UserMessage } from './UserMessage';
import { restoreComposerFocus } from './queueFocus';
import { queuedInputFeedback } from './transport/queuedInputs';
import { queuedOutcomeText } from './transport/queuedCommandOutcomes';
import styles from './QueuedMessageEditor.module.css';
import './QueuedMessages.css';
import timeline from './TurnLayout.module.css';

export interface QueuedMessageItem {
  readonly responseId: string;
  readonly commandId: string;
  readonly revision: number;
  readonly input: string;
  readonly busy?: boolean;
  readonly error?: string;
  readonly needsRecovery?: boolean;
  readonly pendingEdit?: string;
  readonly editBlocked?: boolean;
  readonly needsReview?: true;
  readonly originalInHistory?: true;
}
interface QueueActions {
  readonly disabled?: boolean;
  readonly onEdit: (item: QueuedMessageItem, input: string) => Promise<void>;
  readonly onRemove: (item: QueuedMessageItem) => Promise<void>;
  readonly onRecover?: (item: QueuedMessageItem) => Promise<void>;
  readonly onRefresh?: () => void;
  readonly uploadAttachment?: UploadAttachment;
  readonly user?: MessageUser;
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
  ...actions
}: QueueActions & { readonly items: readonly QueuedMessageItem[] }) {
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
  onRefresh,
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
  const recovery = queuedInputFeedback[item.pendingEdit === undefined ? 'remove' : 'edit'];
  const feedback =
    error ??
    item.error ??
    (!unavailable && item.needsRecovery && !item.needsReview ? recovery.uncertain : undefined);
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
      setError(kind === 'remove' ? queuedInputFeedback.remove.uncertain : recovery.uncertain);
    } finally {
      active.current = false;
    }
  }
  const recoveryActions = (
    <>
      {canRecover ? (
        <Button
          size="sm"
          disabled={busy}
          title={recovery.description}
          onClick={() => void run('recover')}
        >
          {working.isPending && working.variables === onRecover
            ? recovery.retrying
            : recovery.retry}
        </Button>
      ) : null}
      {item.needsReview && onRefresh ? (
        <Button size="sm" onClick={onRefresh}>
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
      <div className={`queued-message__body${compact ? ` ${styles.pendingEditBody}` : ''}`}>
        {!unavailable ? (
          <>
            <div className="queued-message__heading">
              {item.needsReview ? (
                <AsyncStatus
                  as="span"
                  className="queued-message__status"
                  kind="refresh"
                  message={queuedOutcomeText.review}
                />
              ) : (
                <span className="queued-message__status">Queued ·</span>
              )}
            </div>
            {!item.originalInHistory ? (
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
            ) : null}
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
                  try {
                    await onEdit(visibleEditor, input);
                    if (available.current) close();
                  } catch (cause) {
                    if (cause instanceof ApiError && cause.code === 'queued_input_conflict')
                      throw new Error(queuedInputFeedback.edit.uncertain, { cause });
                    throw cause;
                  }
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
            {visibleEditor || item.needsReview ? null : (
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
              compact && feedback === queuedInputFeedback.edit.uncertain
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
  canUse,
}: {
  readonly drafts: readonly { key: string; text: string }[];
  readonly onDismiss?: (key: string) => void;
  readonly canUse?: () => boolean;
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
          canUse={canUse}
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
  canUse,
  actions,
}: {
  readonly text: string;
  readonly label: string;
  readonly description: string;
  readonly onDismiss?: () => void;
  readonly canUse?: () => boolean;
  readonly actions?: ReactNode;
}) {
  const [copy, setCopy] = useState<'idle' | 'copying' | 'copied' | 'failed'>('idle');
  const [dismissFailed, setDismissFailed] = useState(false);
  const copyButton = (
    <Button
      size="sm"
      disabled={copy === 'copying'}
      onClick={async () => {
        if (canUse?.() === false) return;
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
            if (canUse?.() === false) return;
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
