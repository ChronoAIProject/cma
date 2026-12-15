import type { TreeAction } from '../shell/Tree';
import type { AppRoute } from '../routing/routes';
import { publishToast, type ToastScope } from '../state/toasts';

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

type SubmissionResult =
  | { readonly kind: 'accepted' }
  | { readonly kind: 'uncertain'; readonly onNavigate: ((route: AppRoute) => void) | undefined };

export function publishSandboxActionToast(
  action: SandboxActionRequest['action'],
  scope: ToastScope,
  result: SubmissionResult,
) {
  const resume = action.kind === 'revive_sandbox';
  if (result.kind === 'accepted') {
    publishToast({
      id: scope.resource,
      scope,
      tone: 'info',
      message: resume ? 'Resume request accepted.' : 'Pause request accepted.',
    });
    return;
  }
  const { onNavigate } = result;
  publishToast({
    id: scope.resource,
    scope,
    tone: 'warning',
    message: resume
      ? 'We couldn’t confirm the resume request. Check Sandbox status before trying again.'
      : 'We couldn’t confirm the pause request. Check Sandbox status before trying again.',
    action: onNavigate
      ? {
          label: 'View Sandbox progress',
          run: () => onNavigate({ kind: 'sandbox', sandboxId: action.sandboxId }),
        }
      : undefined,
  });
}
