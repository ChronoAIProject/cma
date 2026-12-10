import { AsyncStatus } from '../ui/AsyncStatus';
import type { AgentStatus } from '../api/types';
import { Button } from '../ui/Button';
import { Presence } from '../ui/Presence';
import type { SandboxInputAvailability } from './sandboxInput';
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

export function canMessage(status: AgentStatus): boolean {
  return status === 'ready' || status === 'working' || status === 'paused';
}

export function placeholder(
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
  savingStartedAt,
}: {
  readonly id: string;
  readonly notice?: string;
  readonly savingStartedAt?: string;
}) {
  return (
    <Presence>
      {notice === undefined && savingStartedAt === undefined ? null : (
        <AsyncStatus as="p" id={id} className="agent-composer__notice" live="polite">
          {notice}
          {savingStartedAt === undefined ? null : (
            <>
              {' '}
              Saving started{' '}
              <time dateTime={savingStartedAt}>{new Date(savingStartedAt).toLocaleString()}</time>.
            </>
          )}
        </AsyncStatus>
      )}
    </Presence>
  );
}
