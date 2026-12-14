import { sandboxStatusPresentation } from '../sandbox/presentation';
import type { SandboxLifecycle, SandboxDetail } from '../api/types';
import { environmentParkedWord } from './status';

type OperationPhase = NonNullable<SandboxLifecycle['operation']>['phase'];

export const lifecycleStageCopy = {
  executing: {
    label: 'Operation in progress',
    detail: 'The Sandbox is carrying out the recorded operation.',
  },
  fencing_rollback: {
    label: 'Recovering environment',
    detail: 'The environment is returning to a safe state.',
  },
} satisfies Record<OperationPhase, { label: string; detail: string }>;

export const sandboxProgressCopy = {
  activity: 'Activity details',
  disconnected: 'Status updates interrupted. Reconnecting; the last confirmed stage is shown.',
  unavailable: 'Sandbox progress is unavailable. Reconnecting.',
  checking: 'Checking sandbox progress',
  background: 'This continues if you leave this page.',
  savedHome: 'Files and installed software are saved with this environment.',
  parkedStage: environmentParkedWord,
  parked: 'The update stopped. Review the update before retrying.',
  elapsed: 'Elapsed',
  checked: 'Last checked',
  started: 'Started',
} as const;

const operationWords = {
  claim_prepared_sandbox: 'Starting environment',
  provision_sandbox: 'Starting environment',
  pause_sandbox: 'Pausing environment',
  revive_sandbox: 'Resuming environment',
  update_sandbox_image: 'Updating environment',
  retire_sandbox: 'Deleting environment',
} as const satisfies Record<NonNullable<SandboxLifecycle['operation']>['opKind'], string>;

export function environmentOperationWord(kind: unknown): string {
  return typeof kind === 'string' && Object.hasOwn(operationWords, kind)
    ? operationWords[kind as keyof typeof operationWords]
    : 'Status unavailable';
}

export function environmentActivityLabel(
  sandbox: Pick<SandboxDetail, 'status' | 'lifecycle' | 'runtimeUpdate'>,
): string {
  const { status, group, label } = sandboxStatusPresentation(sandbox);
  if (group === 'needs_attention') return label;
  const operation = sandbox.lifecycle?.operation;
  if (
    operation === undefined ||
    status === 'failed' ||
    status === 'retired' ||
    (status === 'retiring' && operation.opKind !== 'retire_sandbox')
  )
    return label;
  const executing = environmentOperationWord(operation.opKind);
  if (operation.phase === 'fencing_rollback' && executing !== 'Status unavailable')
    return lifecycleStageCopy.fencing_rollback.label;
  return operation.phase === 'executing' ? executing : 'Status unavailable';
}
