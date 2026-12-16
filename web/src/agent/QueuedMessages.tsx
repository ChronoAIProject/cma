import { ApiError } from '@cma/client';
import { useQueuedMessageMutation } from '../data/queuedMessageMutation';
import { useFocusRecovery } from '../ui/focus/useFocusRecovery';
import { focusTarget } from '../ui/focus';
import { AsyncStatus } from '../ui/AsyncStatus';
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Button } from '../ui/Button';
import { Presence } from '../ui/Presence';
import { presentUserMessage, type UploadAttachment } from './attachments';
import type { MessageUser } from './MessageIdentity';
import { IconCloseOutline16 } from '../ui/icons';
import { QueuedMessageEditor } from './QueuedMessageEditor';
import { UserMessage } from './UserMessage';
import { queuedInputFeedback } from './transport/queuedInputs';
import type { QueuedInputsControl } from './transport/queuedInputsStatus';
import styles from './QueuedMessageEditor.module.css';
import './QueuedMessages.css';
import timeline from './TurnLayout.module.css';
import {
  queuedDraftKey,
  readQueuedDrafts,
  subscribeDrafts,
  writeQueuedDraft,
  type QueuedDraftScope,
} from '../state/agentDrafts';

type DraftScope = QueuedDraftScope & { readonly canUse: () => boolean };

export interface QueuedMessageItem {
  readonly responseId: string;
  readonly commandId: string;
  readonly revision: number;
  readonly input: string;
  readonly busy?: boolean;
  readonly error?: string;
  readonly needsRecovery?: boolean;
  readonly pendingEdit?: string;
}
interface QueueActions {
  readonly disabled?: boolean;
  readonly onEdit: QueuedInputsControl['edit'];
  readonly onRemove: QueuedInputsControl['remove'];
  readonly onRecover?: QueuedInputsControl['recover'];
  readonly uploadAttachment?: UploadAttachment;
  readonly user?: MessageUser;
  readonly draftScope?: DraftScope;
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
  const [saved, setSaved] = useState<QueuedDraftScope & ReturnType<typeof readQueuedDrafts>>();
  const scope = actions.draftScope;
  const currentScope = scope && saved?.owner === scope.owner && saved.agentId === scope.agentId;
  useEffect(() => {
    if (currentScope || !scope?.canUse()) return;
    const { owner, agentId } = scope;
    queueMicrotask(() => {
      if (!scope.canUse()) return;
      try {
        setSaved({ owner, agentId, ...readQueuedDrafts(scope) });
      } catch {
        setSaved({ owner, agentId, drafts: [], unreadable: true });
      }
    });
  }, [scope, currentScope]);
  useEffect(
    () =>
      subscribeDrafts((owner, agent, revision) => {
        setSaved((current) => {
          if (!current || current.owner !== owner || (agent && agent !== current.agentId))
            return current;
          if (revision === undefined) return { ...current, drafts: [], unreadable: false };
          return {
            ...current,
            drafts: current.drafts.filter(({ value }) => value.revision !== revision),
          };
        });
      }),
    [],
  );
  const restored = currentScope ? saved.drafts : [];
  const savedUnreadable = currentScope && saved.unreadable;
  const dismissRestored = (draft: (typeof restored)[number]) => {
    if (!scope?.canUse()) return;
    writeQueuedDraft(scope, draft.key, draft.value.revision);
    setSaved(
      (current) =>
        current && {
          ...current,
          drafts: current.drafts.filter(({ key }) => key !== draft.key),
        },
    );
  };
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
  if (stored.source !== items)
    setStored({
      source: items,
      rows: retainExitingRows(stored.rows, items),
    });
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
      {items.length || retained.length || restored.length || savedUnreadable ? (
        <section
          className={`queued-messages ${timeline.queuedMessages}${editingKeys.size || restored.length ? ` ${styles.editingQueue}` : ''}${retained.length || restored.length ? ` ${styles.retainedQueue}` : ''}`}
          aria-label={items.length ? 'Queued messages' : 'Retained drafts'}
        >
          <h3 className="sr-only">
            {items.length ? 'Queued' : 'Retained drafts'}{' '}
            <span>{items.length || retained.length + restored.length}</span>
          </h3>
          {savedUnreadable ? (
            <AsyncStatus kind="refresh" message="A saved draft could not be recovered." />
          ) : null}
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
            {restored.map((draft, index) => (
              <li key={draft.key} className="queued-messages__item">
                <article
                  className="queued-message"
                  aria-label={`Retained message draft ${retained.length + index + 1}`}
                >
                  <QueuedMessageEditor
                    input={draft.value.content}
                    restored={draft.value}
                    draftScope={scope}
                    disabled
                    unavailable
                    onCancel={() => dismissRestored(draft)}
                  />
                </article>
              </li>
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
  draftScope,
}: QueueActions & {
  readonly item: QueuedMessageItem;
  readonly position: number;
  readonly unavailable: boolean;
  readonly onEditingChange: (editing: boolean) => void;
}) {
  const [editing, setEditing] = useState<QueuedMessageItem>();
  const [editSequence, setEditSequence] = useState(0);
  const [editKey, setEditKey] = useState<string>();
  const [error, setError] = useState<string>();
  const active = useRef(false);
  const available = useRef(!unavailable);
  useLayoutEffect(() => {
    available.current = !unavailable;
  }, [unavailable]);
  const row = useRef<HTMLElement>(null);
  const opener = useRef<HTMLDivElement>(null);
  const { itemRef } = useFocusRecovery({
    rootRef: row,
    keys: editing ? ['editor'] : [],
    fallbackRef: editing ? row : opener,
  });
  const working = useQueuedMessageMutation((action: NonNullable<typeof onRecover>) => action(item));
  const busy = disabled || (!unavailable && item.busy === true) || working.isPending;
  const locked = busy || item.needsRecovery === true || unavailable;
  const close = () => {
    setEditing(undefined);
    onEditingChange(false);
  };
  const closeUnavailable = () => {
    const element = row.current;
    if (element?.contains(element.ownerDocument.activeElement)) {
      focusTarget(
        element
          .closest('[data-active-conversation]')
          ?.querySelector<HTMLTextAreaElement>('.agent-composer textarea:not(:disabled)'),
        { preventScroll: true },
      );
    }
    close();
  };
  const edit = () => {
    if (!locked) {
      setError(undefined);
      setEditSequence((sequence) => sequence + 1);
      setEditKey(draftScope && queuedDraftKey(draftScope, item.responseId, item.commandId));
      setEditing(item);
      onEditingChange(true);
    }
  };
  const canRecover = item.needsRecovery && onRecover;
  const recovery = queuedInputFeedback[item.pendingEdit === undefined ? 'remove' : 'edit'];
  const feedback =
    error ?? item.error ?? (!unavailable && item.needsRecovery ? recovery.uncertain : undefined);
  async function run(kind: 'remove' | 'recover') {
    if (unavailable || active.current || busy || (kind === 'remove' && locked)) return;
    const action = kind === 'remove' ? onRemove : onRecover;
    if (!action) return;
    active.current = true;
    setError(undefined);
    try {
      const confirmed = await working.mutateAsync(action);
      if (kind === 'recover' && confirmed !== false && available.current) close();
    } catch {
      setError(kind === 'remove' ? queuedInputFeedback.remove.uncertain : recovery.uncertain);
    } finally {
      active.current = false;
    }
  }
  return (
    <article
      ref={row}
      tabIndex={-1}
      className="queued-message"
      aria-label={`${unavailable ? 'Retained message draft' : 'Queued message'} ${String(position)}`}
    >
      <div className="queued-message__body">
        {!unavailable ? (
          <>
            <div className="queued-message__heading">
              <span className="queued-message__status">Queued ·</span>
            </div>
            <div
              className="queued-message__content"
              ref={opener}
              role="button"
              tabIndex={locked ? -1 : 0}
              aria-disabled={locked}
              aria-label="Edit queued message content"
              hidden={editing !== undefined}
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
          {editing ? (
            <div className="queued-message__editor-frame" ref={itemRef('editor')}>
              <QueuedMessageEditor
                key={editSequence}
                input={editing.input}
                disabled={busy || (!unavailable && item.needsRecovery === true)}
                unavailable={unavailable}
                uploadAttachment={uploadAttachment}
                draftScope={draftScope}
                draftKey={editKey}
                onCancel={unavailable ? closeUnavailable : close}
                onSave={async (input, clearDraft, revision) => {
                  if (unavailable) throw new Error('This message is no longer queued.');
                  try {
                    const confirmed = revision
                      ? await onEdit(editing, input, revision)
                      : await onEdit(editing, input);
                    if (confirmed === false) throw new Error(queuedInputFeedback.edit.uncertain);
                    if (available.current) {
                      clearDraft();
                      close();
                    }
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
        {!unavailable && item.needsRecovery && item.pendingEdit !== undefined ? (
          <PendingQueuedEdit key={item.pendingEdit} text={item.pendingEdit} />
        ) : null}
        {!unavailable && (!editing || canRecover) ? (
          <div className="queued-message__actions">
            {editing ? null : (
              <Button
                size="sm"
                icon={<IconCloseOutline16 />}
                aria-label={`Remove queued message ${position}`}
                title="Remove queued message"
                disabled={locked}
                onClick={() => void run('remove')}
              />
            )}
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
          </div>
        ) : null}
        {!unavailable && feedback ? (
          <p className="queued-messages__error" role="alert">
            {feedback}
          </p>
        ) : null}
      </div>
    </article>
  );
}

function PendingQueuedEdit({ text }: { readonly text: string }) {
  return (
    <SavedQueuedEdit
      text={text}
      label="Edit awaiting confirmation"
      description="The edit is saved in this browser. It has not been confirmed."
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
    <section aria-label="Unapplied queued edits">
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
}: {
  readonly text: string;
  readonly label: string;
  readonly description: string;
  readonly onDismiss?: () => void;
  readonly canUse?: () => boolean;
}) {
  const [copy, setCopy] = useState<'idle' | 'copying' | 'copied' | 'failed'>('idle');
  const [dismissFailed, setDismissFailed] = useState(false);
  return (
    <div className="queued-message__editor-frame queued-message-editor">
      <label>
        {label}
        <textarea readOnly value={text} rows={3} />
      </label>
      <p>{description}</p>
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
