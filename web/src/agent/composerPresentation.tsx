import { AsyncStatus } from '../ui/AsyncStatus';
import type { AgentStatus } from '../api/types';
import { Button } from '../ui/Button';
import { Presence } from '../ui/Presence';
import { sandboxCheckingNotice, type SandboxInputAvailability } from './sandboxInput';
import type { ComposerProps } from './ComposerProps';
import { RESTART_AVAILABLE_MESSAGE, STOPPED_AGENT_MESSAGE } from './stopAgentCopy';

export function composerInputAvailability(
  availability: SandboxInputAvailability,
  readOnly: boolean,
  accessUncertain: boolean,
  connected: boolean,
): SandboxInputAvailability {
  if (readOnly)
    return {
      ...availability,
      allowed: false,
      notice: accessUncertain
        ? availability.notice
        : 'Only the owner can send messages to this agent.',
    };
  return connected ? availability : { ...availability, allowed: false };
}

function canMessage(status: AgentStatus): boolean {
  return status === 'ready' || status === 'working' || status === 'paused';
}

function placeholder(
  status: AgentStatus,
  restartAvailable: boolean,
  queueAvailable?: boolean,
): string {
  if (queueAvailable === false) return 'Keep a draft until sending is available';
  if (queueAvailable === true) return "Add a follow-up — it'll be queued while the agent works";
  if (status === 'starting') return 'Message Agent';
  if (status === 'waiting_approval') return 'Resolve the approval to continue.';
  if (status === 'stopped')
    return restartAvailable ? RESTART_AVAILABLE_MESSAGE : STOPPED_AGENT_MESSAGE;
  if (status === 'deleted') return 'This Agent was deleted.';
  if (status === 'failed') return 'This Agent is unavailable.';
  return 'Reply to Chrono Agent…';
}

type MessageGates = Pick<
  ComposerProps,
  | 'status'
  | 'running'
  | 'queueWhileRunning'
  | 'queueWhileStarting'
  | 'steeringMode'
  | 'controlsUnavailable'
  | 'busy'
  | 'sending'
  | 'waiting'
  | 'fundingBlocked'
  | 'inputAvailability'
  | 'draft'
  | 'firstTextSend'
  | 'onRestart'
>;

type DraftDispatch =
  | { readonly kind: 'blocked' | 'direct' }
  | {
      readonly kind: 'verify-first-text';
      readonly start: NonNullable<ComposerProps['firstTextSend']>['start'];
    };

export function messageCapability(gates: MessageGates) {
  const { status, running, queueWhileRunning, busy, firstTextSend } = gates;
  const recoveryBlocked = gates.draft?.recoveryBlocked === true;
  const inputBlocked = !gates.inputAvailability.allowed || recoveryBlocked;
  const starting = status === 'starting' && gates.queueWhileStarting === true;
  const usable = canMessage(status) || starting;
  const steering =
    running && queueWhileRunning && gates.steeringMode !== 'send'
      ? (gates.steeringMode ?? 'queue')
      : undefined;
  const controlsBlocked =
    (running && !queueWhileRunning) || (steering === 'interrupt' && gates.controlsUnavailable);
  const locked = gates.sending === true;
  const canDispatch = usable && !controlsBlocked && !locked && !busy && !gates.fundingBlocked;
  const canQuickSend = canDispatch && !inputBlocked;
  const mode = canQuickSend ? (steering ?? 'send') : 'draft-only';
  const canEditCommands = usable && !inputBlocked && !busy && !locked;

  function dispatchFor({
    message,
    hasAttachments,
    attachmentsBlocked,
  }: {
    readonly message: string;
    readonly hasAttachments: boolean;
    readonly attachmentsBlocked: boolean;
  }): DraftDispatch {
    if (!canDispatch || message === '' || attachmentsBlocked) return { kind: 'blocked' };
    if (firstTextSend?.available && !hasAttachments && !recoveryBlocked && !message.startsWith('/'))
      return { kind: 'verify-first-text', start: firstTextSend.start };
    return { kind: canQuickSend ? 'direct' : 'blocked' };
  }

  return {
    mode,
    usable,
    steering,
    canQuickSend,
    canEditCommands,
    canFocus: canEditCommands && !controlsBlocked,
    restoreDisabled: !usable || inputBlocked || locked,
    attachmentsLocked: locked,
    attachmentEnabled: (status === 'ready' || status === 'working') && !inputBlocked && !busy,
    forMessage(facts: Parameters<typeof dispatchFor>[0]) {
      const dispatch = dispatchFor(facts);
      // A text that waits to go out is more than a draft.
      const draftOnly =
        usable &&
        mode === 'draft-only' &&
        dispatch.kind === 'blocked' &&
        gates.waiting?.text !== 'in-box';
      const steeringHint = usable && !draftOnly && !starting ? steering : undefined;
      const inputPlaceholder =
        steeringHint === 'interrupt'
          ? 'Interrupt with a new message'
          : placeholder(
              status,
              gates.onRestart !== undefined,
              draftOnly ? false : steeringHint === 'queue' ? true : undefined,
            );
      return {
        dispatch,
        draftOnly,
        inputPlaceholder,
        showSubmit: !running || (facts.message !== '' && queueWhileRunning === true),
        sendLabel:
          steering === 'queue'
            ? 'Queue message'
            : steering === 'interrupt'
              ? 'Interrupt with message'
              : 'Send message',
      };
    },
  };
}

export function FirstTextSendNotice({ onCancel }: { readonly onCancel: () => void }) {
  return (
    <div className="agent-composer__notice">
      <AsyncStatus as="span" live="polite">
        Checking connections before sending…
      </AsyncStatus>{' '}
      <Button size="sm" onClick={onCancel}>
        Cancel send
      </Button>
    </div>
  );
}

export function ComposerStatusNotice({
  id,
  notice,
}: {
  readonly id?: string;
  readonly notice?: string;
}) {
  return (
    <Presence>
      {notice === undefined ? null : (
        <AsyncStatus
          as="p"
          id={id}
          className={notice === sandboxCheckingNotice ? 'sr-only' : 'agent-composer__notice'}
          live="polite"
        >
          {notice}
        </AsyncStatus>
      )}
    </Presence>
  );
}
