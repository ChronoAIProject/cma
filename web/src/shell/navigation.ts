import type { SandboxDetail, WorkspaceDetail } from '../api/types';
export { allSandboxes, loadNavigation, useNavigation } from '../data/navigation';

export interface NavigationSandbox {
  readonly sandbox: SandboxDetail;
  readonly workspaces: readonly WorkspaceDetail[];
}

export type NavigationState =
  | { readonly status: 'loading' }
  | {
      readonly status: 'ready';
      readonly items: readonly NavigationSandbox[];
      readonly refreshError?: string;
    }
  | { readonly status: 'error'; readonly message: string };

/** The Agent's navigation row and the Sandbox it works in, once the hierarchy has loaded. */
export function navigationAgent(navigation: NavigationState, agentId: string | undefined) {
  if (navigation.status !== 'ready' || agentId === undefined) return undefined;
  for (const { sandbox, workspaces } of navigation.items) {
    for (const workspace of workspaces) {
      const agent = workspace.agents.find(({ id }) => id === agentId);
      if (agent !== undefined) return { agent, sandbox };
    }
  }
  return undefined;
}
