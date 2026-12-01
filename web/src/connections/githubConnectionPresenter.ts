import type { GitHubConnection, GitHubInventory } from './githubConnectionSchema';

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
  const accounts = rows.flatMap(({ account }) => (account ? [account.login.toLowerCase()] : []));
  return new Set(accounts).size !== accounts.length;
}

export function githubApprovalAvailability(connection: GitHubConnection) {
  if (
    connection.granted_scopes?.includes('repo') &&
    connection.account?.observed_scopes?.includes('repo')
  )
    return 'eligible';
  if (connection.granted_scopes === null || connection.account?.observed_scopes == null)
    return 'unverified';
  return 'insufficient';
}

export type GitHubConnectionReport = GitHubInventory | { readonly kind: 'loading' };
