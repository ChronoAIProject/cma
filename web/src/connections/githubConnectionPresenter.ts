import type { GitHubConnectionReport } from './githubConnectionProjection';
import { isGitHubConnectionId, type GitHubConnection } from './githubConnectionSchema';

export function connectionLabel(connection: GitHubConnection, rows: readonly GitHubConnection[]) {
  // Extend matching suffixes only as far as needed to distinguish the grants.
  let length = 6;
  while (
    length < connection.id.length &&
    rows.some(
      (other) =>
        other.id !== connection.id && other.id.slice(-length) === connection.id.slice(-length),
    )
  )
    length += 1;
  const reference =
    connection.id.length > length ? `…${connection.id.slice(-length)}` : connection.id;
  return `${connection.label} (${reference})`;
}

export function hasSharedGitHubAccount(rows: readonly GitHubConnection[]) {
  const accounts = rows.flatMap(({ account, state }) => {
    const key = state === undefined ? account?.login.toLowerCase() : account?.accountKey;
    return key ? [key] : [];
  });
  return new Set(accounts).size !== accounts.length;
}

export function githubApprovalAvailability(
  connection: GitHubConnection,
  report: GitHubConnectionReport,
) {
  if (report.kind === 'loading') return 'unverified';
  if (report.source === 'projection' && !report.canApproveExactConnection) return 'unsupported';
  if (connection.state === 'revoked' || connection.state === 'inactive') return 'inactive';
  if (connection.state === 'unknown') return 'unverified';
  if (connection.granted_scopes?.includes('repo') && connection.observedScopes?.includes('repo'))
    return 'eligible';
  if (connection.granted_scopes === null || connection.observedScopes == null) return 'unverified';
  return 'insufficient';
}

export function canSelectGitHubGrant(report: GitHubConnectionReport, id: string) {
  const connection = report.kind === 'available' && report.rows.find((row) => row.id === id);
  return !!connection && githubApprovalAvailability(connection, report) === 'eligible';
}

export function currentGitHubBinding(report: GitHubConnectionReport, legacyId?: string | null) {
  if (report.kind === 'loading' || report.source !== 'projection') {
    return {
      state: legacyId && isGitHubConnectionId(legacyId) ? 'applied' : 'unknown',
      appliedId: legacyId && isGitHubConnectionId(legacyId) ? legacyId : undefined,
      pendingId: undefined,
    };
  }
  const binding = report.binding;
  if (
    binding.state === 'applied' &&
    binding.applied_connection_id &&
    isGitHubConnectionId(binding.applied_connection_id) &&
    binding.scope_revision !== undefined &&
    binding.credential_generation !== undefined
  )
    return { state: 'applied', appliedId: binding.applied_connection_id };
  if (
    binding.state === 'applying' &&
    binding.pending_connection_id &&
    isGitHubConnectionId(binding.pending_connection_id)
  )
    return { state: 'applying', pendingId: binding.pending_connection_id };
  return { state: binding.state === 'unselected' ? 'unselected' : 'unknown' };
}
