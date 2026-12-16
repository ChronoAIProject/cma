import type { SandboxDetail, WorkspaceDetail } from '../api/types';
import { REQUIRED_AGENT_SCOPES } from '../agent/requiredScopes';
import { connectionUrl } from '../connections/client';
import { isCodexConnection } from '../profiles/modelProvider';
import type { SandboxContents } from '../resources/retainedOwnerViews';
import { protocolCopy } from '../vocabulary/protocolCopy';

export { deletionDisplayName as environmentName } from '../deletionDisplayName';

export const connectedToolStates = {
  empty: {
    title: 'No connected tools',
    description: 'Add a tool to make it available to tasks in this environment.',
  },
  unreported: {
    title: 'Connected tools not reported',
    description: 'Current connections are unavailable.',
  },
};

export const installedSkillsUnreported = {
  title: 'Installed skills not reported',
  description: 'The current list of installed skills is unavailable.',
};

export const optionalTool = (id: string) =>
  !isCodexConnection(id) && !REQUIRED_AGENT_SCOPES.some((required) => required === id);

export function optionalSandboxServices(sandbox: SandboxDetail, contents?: SandboxContents) {
  const reach =
    sandbox.nyxidServices ?? contents?.agents.find(({ status }) => status !== 'deleted')?.reach;
  return reach?.filter(optionalTool);
}

export function missingWorkspaceDetails(
  sandbox: SandboxDetail,
  details: readonly WorkspaceDetail[] = [],
) {
  return sandbox.workspaces.filter(
    ({ id, status }) => status !== 'removed' && !details.some((workspace) => workspace.id === id),
  );
}

const opaqueMetadata =
  /\b(?:[a-f\d]{24}|[a-f\d]{8}(?:-[a-f\d]{4}){3}-[a-f\d]{12})\b|[a-z\d_-]{32,}/i;

export function environmentMetadata(value: string | null | undefined, fallback: string): string {
  return value && !opaqueMetadata.test(value) && !protocolCopy.test(value) ? value : fallback;
}

export function environmentWorkspacePath(path: string | undefined): string {
  return path?.startsWith('/') ? environmentMetadata(path, '') : '';
}

export function environmentPublicUrl(value: string | undefined): string | undefined {
  const safeUrl = value && connectionUrl(value);
  if (!safeUrl) return undefined;
  const url = new URL(safeUrl);
  // Public catalogue and repository addresses have no query or fragment.
  if (url.search || url.hash) return undefined;
  try {
    if (environmentMetadata(decodeURIComponent(url.href), '')) return url.href;
  } catch {
    // Encoded paths must pass the same presentation checks as literal paths.
    return undefined;
  }
}

export function environmentRepositoryVersionStatus(value: string | undefined): string {
  if (!value) return 'Not prepared yet';
  return /^(?:[a-f0-9]{40}|[a-f0-9]{64})$/i.test(value) ? 'Version ready' : 'Version unavailable';
}

export function environmentFailureGuidance(failureClass: string | undefined): string {
  if (failureClass === 'install_failed')
    return 'Review the install commands before creating a replacement Sandbox.';
  return 'Review the environment details for the next step.';
}

export function environmentVersion(value: string | null | undefined): string {
  return value && /^[\w.@:/-]+$/.test(value) && !value.startsWith('sha256:')
    ? environmentMetadata(value, 'Not reported')
    : 'Not reported';
}

export function environmentRuntimeRelease(value: string | null | undefined): string {
  return value && value.length <= 24 && /^v?\d+\.\d+(?:\.\d+)?$/.test(value)
    ? value
    : 'Not reported';
}

export function environmentSandboxRelease({ runtimeUpdate, runtimeVersion }: SandboxDetail) {
  if (!runtimeUpdate) return environmentRuntimeRelease(runtimeVersion);
  if (runtimeUpdate.currentVersionConfirmed === false) return 'Not reported';
  return environmentRuntimeRelease(runtimeUpdate.currentVersion);
}

export function environmentDate(value: string): string | undefined {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return;
  return new Intl.DateTimeFormat(undefined, { dateStyle: 'medium' }).format(date);
}
