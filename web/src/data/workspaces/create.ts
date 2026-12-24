import type { CreateInlineWorkspaceInput, WorkspaceDetail } from '../../api/types';
import { defineCommand } from '../command/spec';

/** The name that CMA gives a Workspace if none is entered. The URL must be valid. */
export function repositoryName(url: string): string {
  const path = new URL(url).pathname.replace(/\/$/, '');
  return path.slice(path.lastIndexOf('/') + 1).replace(/\.git$/, '');
}

export function newWorkspaceName({ name, source }: CreateInlineWorkspaceInput): string {
  return name ?? (source.type === 'empty' ? 'workspace' : repositoryName(source.url));
}

function sameSource(asked: CreateInlineWorkspaceInput['source'], found: WorkspaceDetail['source']) {
  if (asked.type === 'empty' || found.type === 'empty') return asked.type === found.type;
  return (
    asked.type === found.type && asked.url === found.url && asked.reference === found.reference
  );
}

/** Add a Workspace to the Sandbox that is the target. */
export const createWorkspace = defineCommand({
  name: 'workspace.create',
  subject: 'New Workspace',
  outcome: 'the Workspace was created',
  shownIn: 'the Workspaces of this Sandbox, under Machine,',
  spends: true,
  keyLasts: '24 hours',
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
      const { createdAt, source } = await client.readWorkspace(named.id, { signal });
      const isNew = Date.parse(createdAt) >= since && sameSource(input.source, source);
      return isNew ? { value: named } : undefined;
    },
  },
  // From `create_inline` and `admit_workspace` on the server. `forbidden` is missing, because the
  // server gives it before and after it looks for the key.
  codes: {
    final: [
      'budget_unavailable',
      'owner_budget_exhausted',
      'platform_budget_exhausted',
      'workspace_not_found',
    ],
  },
  refusals: {
    forbidden: 'You do not have permission to add a Workspace to this Sandbox.',
    sandbox_not_ready: 'This Sandbox is not ready. Wait until it is, or choose another Sandbox.',
    workspace_limit_reached:
      'This Sandbox has reached its Workspace limit. Remove an unused Workspace, or choose another Sandbox.',
    workspace_name_conflict:
      'This workspace name is already in use. Choose another workspace name.',
    // The server uses this code for the Sandbox that should receive the Workspace.
    workspace_not_found: 'This Sandbox is no longer available.',
    workspace_profile_invalid:
      'CMA did not accept the name or the repository. Check both, then try again.',
  },
});
