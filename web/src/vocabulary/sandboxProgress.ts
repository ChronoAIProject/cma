import type { SandboxLifecycle } from '../api/types';

type OperationPhase = NonNullable<SandboxLifecycle['operation']>['phase'];

export const lifecycleStageCopy = {
  executing: {
    label: 'Operation in progress',
    detail: 'The Sandbox is carrying out the recorded operation.',
  },
  fencing_rollback: {
    label: 'Rolling back the operation',
    detail: 'The Sandbox is securing its retained state before recovery can continue.',
  },
} satisfies Record<OperationPhase, { label: string; detail: string }>;

export const sandboxProgressCopy = {
  activity: 'Activity details',
  disconnected: 'Status updates interrupted. Reconnecting; the last confirmed stage is shown.',
  unavailable: 'Sandbox progress is unavailable. Reconnecting.',
  checking: 'Checking sandbox progress',
  background: 'This operation continues if you close this page.',
  savedHome: 'Your sandbox keeps its files and installed software on its saved home.',
  parkedStage: 'Runtime update stopped',
  parked:
    'The runtime update stopped. Your home and conversations are retained. Review the runtime update before retrying.',
  elapsed: 'Elapsed',
  checked: 'Last checked',
  started: 'Started',
} as const;
