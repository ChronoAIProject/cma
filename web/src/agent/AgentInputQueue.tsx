import type { AgentController } from './controller';
import type { UploadAttachment } from './attachments';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
import {
  changeActions,
  commandOf,
  InputMessages,
  isOpen,
  messageView,
  STATUS_UNREAD,
  waitsForSandbox,
  type Input,
  type QueueChange,
  type QueueView,
  type SandboxStart,
  type WaitingMessage,
} from './live';
import {
  QueuedMessages,
  queuedInputFeedback,
  UnappliedQueuedEdits,
  type QueuedMessageItem,
} from './QueuedMessages';
import { retrySentence } from '../vocabulary/limits';
import timeline from './TurnLayout.module.css';

/**
 * What stands between the conversation and the message box: the messages that need a decision, those
 * that wait, and edits that came too late.
 */
export function AgentInputQueue({
  controller: { messages, listUnreadable },
  input,
  waiting,
  queue,
  sandbox,
  box,
  find,
  mayTakeFocus,
  showEdits,
  disabled,
  uploadAttachment,
  onEditing,
}: {
  readonly controller: Pick<AgentController, 'messages' | 'listUnreadable'>;
  /** From `useCurrentInput`. */
  readonly input: Input;
  readonly waiting: readonly WaitingMessage[];
  readonly queue: QueueView;
  /** What the first message that waits still needs from the Sandbox. */
  readonly sandbox: SandboxStart;
  readonly box: React.ComponentProps<typeof InputMessages>['box'];
  readonly find: React.ComponentProps<typeof InputMessages>['find'];
  readonly mayTakeFocus: () => boolean;
  /** The texts that were not applied are for the owner only. */
  readonly showEdits: boolean;
  /** Nobody can change what waits at the moment. */
  readonly disabled: boolean;
  readonly uploadAttachment?: UploadAttachment;
  readonly onEditing: (editing: boolean) => void;
}) {
  const items = waiting.map((message, index) =>
    queuedItem(input, message, index === 0 ? waitsForSandbox(sandbox) : undefined),
  );
  // An edit that nobody has applied yet never leaves the screen: it stands at its message or here.
  const atRow = items.map(({ commandId }) => changeAtRow(input, commandId));
  const edits = input.changes.filter(isEdit).filter((change) => !atRow.includes(change));
  return (
    <>
      <InputMessages
        placement={timeline.messagesPlacement}
        input={input}
        queue={queue}
        sentElsewhere
        box={box}
        onAction={messages.act}
        find={find}
        mayTakeFocus={mayTakeFocus}
      />
      {listUnreadable ? (
        <p className="queued-messages__error">
          <AsyncStatus
            as="span"
            kind="refresh"
            message="The message queue could not be refreshed. Your messages are retained."
          />{' '}
          <Button size="sm" onClick={messages.readListAgain}>
            Refresh queue
          </Button>
        </p>
      ) : null}
      <QueuedMessages
        items={items}
        disabled={disabled}
        onEdit={async ({ commandId, revision }, text) => {
          const answer = messages.change(commandId, { text, revision });
          const until = heldUntil(input, commandId);
          if (!answer)
            throw new Error(until ? retrySentence(until) : queuedInputFeedback.edit.notTaken);
          await answer;
        }}
        onRemove={async ({ commandId, revision }) => messages.change(commandId, { revision })}
        onRecover={async ({ commandId }) => {
          const change = changeAtRow(input, commandId);
          if (change) await messages.repeatChange(change.key);
        }}
        onDismissEdit={({ commandId }) => {
          const change = changeAtRow(input, commandId);
          if (change) messages.discardChange(change.key);
        }}
        onDismissRemoval={({ commandId }) => {
          const removal = endedRemoval(input, commandId);
          if (removal) messages.discardChange(removal.key);
        }}
        onRefresh={async ({ commandId }) => {
          const message = waiting.find((row) => commandIdOf(row) === commandId);
          if (message) await messages.act(message.id, 'status');
        }}
        onEditing={onEditing}
        uploadAttachment={uploadAttachment}
      />
      {showEdits ? (
        <UnappliedQueuedEdits
          drafts={edits.map((edit) => savedEdit(input, edit))}
          onDismiss={messages.discardChange}
        />
      ) : null}
    </>
  );
}

type Edit = QueueChange & { readonly text: string };
const isEdit = (change: QueueChange): change is Edit => change.text !== undefined;
const changesOf = ({ changes }: Input, commandId: string) =>
  changes.filter((change) => change.commandId === commandId);
/** What the row of a message can repeat: the request without an answer, or a refused edit anew. */
const changeAtRow = (input: Input, commandId: string) =>
  changesOf(input, commandId).find(isOpen) ??
  changesOf(input, commandId).find(({ anew }) => anew === true);
/** It was not removed, or nobody can say so. */
const endedRemoval = (input: Input, commandId: string) =>
  changesOf(input, commandId).find((change) => !isEdit(change) && !isOpen(change));

function savedEdit({ messages }: Input, { key, commandId, text, phase, reason, anew }: Edit) {
  const { label, uncertain, unknown, compare, refused, late } = queuedInputFeedback.edit;
  if (phase === 'sending' || phase === 'unconfirmed')
    return { key, text, label: label.open, description: uncertain, open: true };
  if (phase === 'unknown') {
    // It is gone if another tab removed it.
    const hasMessage = messages.some((message) => commandOf(message) === commandId);
    const description = hasMessage ? `${unknown} ${compare}` : unknown;
    return { key, text, label: label.unknown, description };
  }
  const description = reason || anew ? [refused, reason].filter(Boolean).join(' ') : late;
  return { key, text, label: label.refused, description };
}

function savedRemoval({ phase, reason }: QueueChange) {
  const { uncertain, refused, late } = queuedInputFeedback.remove;
  if (phase !== 'unknown' && !reason) return late;
  return [phase === 'unknown' ? uncertain : refused, reason].filter(Boolean).join(' ');
}

/** The time that the server has named for the next change of this message. */
function heldUntil(input: Input, commandId: string) {
  const until = Math.max(0, ...changesOf(input, commandId).map(({ retryAt }) => retryAt ?? 0));
  return until > Date.now() ? until : undefined;
}

const commandIdOf = ({ id, delivery }: WaitingMessage) =>
  delivery.phase === 'accepted' ? delivery.commandId : id;

function queuedItem(
  input: Input,
  message: WaitingMessage,
  waitsFor: string | undefined,
): QueuedMessageItem {
  const { text, delivery, waiting } = message;
  const commandId = commandIdOf(message);
  const change = changeAtRow(input, commandId);
  const edit = change && isEdit(change) ? change : undefined;
  const removal = endedRemoval(input, commandId);
  // The edit goes out for the present message then, which the person may not have read again.
  const changedSince = edit?.anew && !waiting.locked && edit.revision !== waiting.revision;
  const accepted = delivery.phase === 'accepted' ? delivery : undefined;
  const view = accepted?.notice && messageView(input, message);
  return {
    commandId,
    responseId: waiting.responseId,
    revision: waiting.revision,
    input: text,
    waitsFor,
    notice: view && {
      status: [view.status, accepted?.unread && STATUS_UNREAD].filter(Boolean).join('. '),
      canRefresh: view.actions.some(({ type, enabled }) => type === 'status' && enabled),
    },
    busy: change?.phase === 'sending',
    locked: waiting.locked,
    needsRecovery: change?.phase === 'unconfirmed',
    // The row itself waits for the time that the server has named.
    canRepeat: change && changeActions(input, change, Infinity).repeat,
    pendingEdit: edit?.text,
    refusedEdit: edit?.anew,
    reason: [change?.reason, changedSince && queuedInputFeedback.edit.changedSince]
      .filter(Boolean)
      .join(' '),
    retryAt: heldUntil(input, commandId),
    error: removal && savedRemoval(removal),
    editBlocked: changesOf(input, commandId).some((row) => isEdit(row) && !isOpen(row)),
  };
}
