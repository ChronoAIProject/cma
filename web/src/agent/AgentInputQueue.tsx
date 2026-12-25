import type { AgentController } from './controller';
import type { UploadAttachment } from './attachments';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
import {
  InputMessages,
  waitsForSandbox,
  type Input,
  type QueueChange,
  type SandboxStart,
  type WaitingMessage,
} from './live';
import {
  QueuedMessages,
  queuedInputFeedback,
  UnappliedQueuedEdits,
  type QueuedMessageItem,
} from './QueuedMessages';
import timeline from './TurnLayout.module.css';

/**
 * What stands between the conversation and the message box: the messages that need a decision, those
 * that wait, and edits that came too late.
 */
export function AgentInputQueue({
  controller: { messages, listUnreadable },
  input,
  waiting,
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
    queuedItem(input.changes, message, index === 0 ? waitsForSandbox(sandbox) : undefined),
  );
  const openChange = ({ commandId }: QueuedMessageItem) =>
    input.changes.find((change) => change.commandId === commandId && isOpen(change));
  const unapplied = input.changes.filter(isUnappliedEdit);
  return (
    <>
      <InputMessages
        placement={timeline.messagesPlacement}
        input={input}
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
          if (!answer) throw new Error(queuedInputFeedback.edit.notTaken);
          await answer;
        }}
        onRemove={async ({ commandId, revision }) => messages.change(commandId, { revision })}
        onRecover={async (item) => {
          const change = openChange(item);
          if (change) await messages.repeatChange(change.key);
        }}
        onEditing={onEditing}
        uploadAttachment={uploadAttachment}
      />
      {showEdits ? (
        <UnappliedQueuedEdits drafts={unapplied} onDismiss={messages.discardChange} />
      ) : null}
    </>
  );
}

/** It has no answer that says how it ended. */
const isOpen = ({ phase }: QueueChange) => phase === 'sending' || phase === 'unconfirmed';

const isUnappliedEdit = (change: QueueChange): change is QueueChange & { readonly text: string } =>
  change.text !== undefined && !isOpen(change);

function queuedItem(
  changes: readonly QueueChange[],
  { id, text, delivery, waiting }: WaitingMessage,
  waitsFor: string | undefined,
): QueuedMessageItem {
  const commandId = delivery.phase === 'accepted' ? delivery.commandId : id;
  const own = changes.filter((change) => change.commandId === commandId);
  const open = own.find(isOpen);
  const failedRemoval = own.find((change) => change.text === undefined && !isOpen(change));
  return {
    commandId,
    responseId: waiting.responseId,
    revision: waiting.revision,
    input: text,
    waitsFor,
    busy: waiting.locked === true || open?.phase === 'sending',
    needsRecovery: open?.phase === 'unconfirmed',
    pendingEdit: open?.text,
    retryAt: open?.retryAt,
    error:
      failedRemoval &&
      [queuedInputFeedback.remove.refused, failedRemoval.reason].filter(Boolean).join(' '),
    editBlocked: own.some(isUnappliedEdit),
  };
}
