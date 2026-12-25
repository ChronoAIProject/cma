import {
  sandboxHasParkedRuntimeUpdate,
  type SandboxRuntimeObservation,
} from '../../sandbox/parkedRuntimeUpdate';
import { historyOf, type Ready } from './readyState';

/** What the Sandbox still has to do before the Agent can take a message. */
export type SandboxStart =
  | 'running'
  | 'starting'
  /** The server starts it for the message that waits, but has not begun yet. */
  | 'paused'
  /** The last start failed. The server tries again as long as the message waits. */
  | 'start-failed'
  /** The server ends every message that waits for it. */
  | 'gone';

/**
 * `before` is the last result on this page. A new attempt after a failed one does not look like a
 * start until it has succeeded. The status names no attempt, so the page has to remember that.
 */
export function sandboxStart(
  sandbox: SandboxRuntimeObservation,
  before?: SandboxStart,
): SandboxStart {
  const failed =
    sandbox.lifecycle?.result?.state === 'failed' && !sandboxHasParkedRuntimeUpdate(sandbox);
  switch (sandbox.status) {
    case 'active':
      return 'running';
    case 'provisioning':
    case 'reviving':
    case 'rotating':
      return failed || before === 'start-failed' ? 'start-failed' : 'starting';
    case 'pausing':
    case 'paused':
      return failed ? 'start-failed' : 'paused';
    case 'failed':
    case 'retiring':
    case 'retired':
      return 'gone';
    default:
      return sandbox.status satisfies never;
  }
}

/**
 * `stopping`: the server has accepted that this reply ends. `unknown`: the page has not read the
 * conversation yet, so nothing says that the next message can run.
 */
export type Reply = 'none' | 'running' | 'stopping' | 'unknown';

export function replyOf(state: Ready, stopping: boolean): Reply {
  const { activeRunId, agentCursor } = state.conversation;
  if (activeRunId !== undefined) return stopping ? 'stopping' : 'running';
  // Until its place in the stream is known, a text does not say what runs.
  return historyOf(state) === 'complete' || agentCursor !== undefined ? 'none' : 'unknown';
}

export interface NextMessage {
  readonly reply: Reply;
  readonly sandbox: SandboxStart;
  /** A person changes the text of a waiting message, and its row must not leave meanwhile. */
  readonly editing: boolean;
}

/** Whether the first message that waits runs without anything else that has to happen first. */
export function startsNext({ reply, sandbox, editing }: NextMessage): boolean {
  const free = reply === 'none' || reply === 'stopping';
  return !editing && free && (sandbox === 'running' || sandbox === 'starting');
}

/** What the first message in the list waits for, if it is the Sandbox. */
export function waitsForSandbox(sandbox: SandboxStart): string | undefined {
  if (sandbox === 'paused') return 'Waiting for the Sandbox to start.';
  if (sandbox === 'start-failed') return 'The Sandbox did not start. Trying again.';
  return undefined;
}
