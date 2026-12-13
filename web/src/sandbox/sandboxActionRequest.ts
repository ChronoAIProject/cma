import type { TreeAction } from '../shell/Tree';
import type { ToastScope } from '../state/toasts';

export interface SandboxActionRequest {
  readonly action: Extract<TreeAction, { kind: 'pause_sandbox' | 'revive_sandbox' }>;
  readonly key: string;
  readonly phase: 'submitting' | 'accepted' | 'uncertain' | 'complete' | 'failed';
  readonly acceptedRevision?: number;
  readonly scope: ToastScope;
}

export function sandboxActionResource(sandboxId: string) {
  return `agent-manager:sandbox:${sandboxId}`;
}
