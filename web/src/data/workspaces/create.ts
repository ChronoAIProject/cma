import type { CreateInlineWorkspaceInput } from '../../api/types';
import { defineCommand } from '../command/spec';

/** The name that CMA gives a Workspace if none is entered. The URL must be valid. */
export function repositoryName(url: string): string {
  const path = new URL(url).pathname.replace(/\/$/, '');
  return path.slice(path.lastIndexOf('/') + 1).replace(/\.git$/, '');
}

export function newWorkspaceName({ name, source }: CreateInlineWorkspaceInput): string {
  return name ?? (source.type === 'empty' ? 'workspace' : repositoryName(source.url));
}

/** Add a Workspace to the Sandbox that is the target. */
export const createWorkspace = defineCommand({
  name: 'workspace.create',
  subject: 'New Workspace',
  outcome: 'the Workspace was created',
  spends: true,
  keepsErrors: true,
  send: (client, sandboxId, input: CreateInlineWorkspaceInput, { key, signal }) =>
    client.createInlineWorkspace(sandboxId, input, { idempotencyKey: key, signal }),
  settle: {
    by: 'lookup',
    find: async (client, sandboxId, input, { since, signal }) => {
      const { workspaces } = await client.readSandbox(sandboxId, { signal });
      const wanted = newWorkspaceName(input);
      // The list keeps removed Workspaces. A name is unique among the others.
      const named = workspaces.find(({ name, status }) => name === wanted && status !== 'removed');
      if (!named) return undefined;
      const { createdAt } = await client.readWorkspace(named.id, { signal });
      return Date.parse(createdAt) >= since ? named : undefined;
    },
  },
  refusals: {
    forbidden: 'You do not have permission to add a Workspace to this Sandbox.',
    sandbox_not_found: 'This Sandbox is no longer available.',
    sandbox_not_ready: 'This Sandbox is not ready. Wait until it is, or choose another Sandbox.',
    workspace_limit_reached:
      'This Sandbox has reached its Workspace limit. Remove an unused Workspace, or choose another Sandbox.',
    workspace_name_conflict:
      'This workspace name is already in use. Choose another workspace name.',
    workspace_profile_invalid:
      'CMA did not accept the name or the repository. Check both, then try again.',
  },
});
