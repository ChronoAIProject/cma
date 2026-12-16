import type { SandboxDetail } from '../api/types';
import { canResumeSandbox } from '../sandbox/lifecycle';
import type { AgentSurfaceProps } from './AgentSurfaceProps';

export interface AccessApprovalResume {
  readonly busy: boolean;
  readonly run: (eligibility: AbortSignal) => void;
}

export function accessApprovalEnvironment(
  sandbox: SandboxDetail | undefined,
  props: AgentSurfaceProps,
  fundingBlocked = false,
) {
  const { viewerId, permissions, onAgentAction, actionsBusy, busySandboxIds, accessUncertain } =
    props;
  const current = !accessUncertain && viewerId && sandbox?.owner === viewerId ? sandbox : undefined;
  const resume: AccessApprovalResume | undefined =
    current &&
    onAgentAction &&
    canResumeSandbox(current, {
      stale: false,
      permitted: permissions?.pauseSandbox === true,
      fundingBlocked,
    })
      ? {
          busy: Boolean(actionsBusy || busySandboxIds?.has(current.id)),
          run: (signal) => onAgentAction({ kind: 'revive_sandbox', sandboxId: current.id }, signal),
        }
      : undefined;
  return { sandboxStatus: current?.status, resume };
}
