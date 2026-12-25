import type { AppRoute } from '../routing/routes';
import type { TreeAction } from '../shell/Tree';
import type { AgentDetail } from '../api/types';

export type ResourceChange = Exclude<
  TreeAction,
  { kind: 'new_agent' | 'new_workspace' | 'export_history' | 'export_retained_conversation' }
>;

/** A resource mutation affects only its own Agent or descendants of its exact parent. */
export function affectsCurrentAgent(
  target: ResourceChange,
  detail: AgentDetail | undefined,
): boolean {
  if (!detail) return false;
  if ('agentId' in target) return target.agentId === detail.id;
  if ('workspaceId' in target) return target.workspaceId === detail.workspace.id;
  return target.sandboxId === detail.sandbox.id;
}

export function affectsCurrentDetail(target: ResourceChange, route: AppRoute): boolean {
  if (
    route.kind === 'sandbox' &&
    (target.kind === 'pause_sandbox' || target.kind === 'revive_sandbox')
  )
    return target.sandboxId === route.sandboxId;
  return true;
}
