import { ProtocolError } from '../api-client/errors';
import {
  repositoryAccessProjection,
  type GitHubConnectionFacts,
} from '../api-client/repository-connection-facts';
import { record } from '../api-client/schema';
import type { ConnectionTarget } from './client';
import {
  githubManagementUrl,
  isGitHubConnectionId,
  parseGitHubInventory,
  type GitHubConnection,
  type GitHubInventory,
} from './githubConnectionSchema';

export type GitHubAssessment = NonNullable<GitHubConnectionFacts['assessment']>;
export type GitHubConnectionReport =
  | { readonly kind: 'loading' }
  | (GitHubInventory & { readonly source?: 'legacy' })
  | ((
      | { readonly kind: 'available'; readonly rows: readonly GitHubConnection[] }
      | { readonly kind: 'unavailable' | 'limit_exceeded' }
    ) & {
      readonly source: 'projection';
      readonly manageUrl?: string;
      readonly binding: GitHubConnectionFacts['binding'];
      readonly assessment?: GitHubAssessment;
      readonly canPreview: boolean;
      readonly canApproveExactConnection: boolean;
    });

function sameTarget(expected: ConnectionTarget, target: GitHubConnectionFacts['target']) {
  if (expected.type === 'sandbox_profile' && target.type === 'sandbox_profile')
    return (
      expected.profile.id === target.profile.id &&
      expected.profile.revision === target.profile.revision
    );
  if (
    expected.type === 'sandbox_profile' ||
    target.type === 'sandbox_profile' ||
    expected.type !== target.type ||
    expected.id !== target.id
  )
    return false;
  if (expected.type === 'agent_service_access' && target.type === 'agent_service_access') {
    const actual = [...target.services].sort();
    return (
      expected.services.length === actual.length &&
      [...expected.services].sort().every((service, index) => service === actual[index])
    );
  }
  return true;
}

function projectedRows(facts: GitHubConnectionFacts, manageUrl: string | undefined) {
  const connections = facts.inventory.connections;
  if (
    connections.length > 12 ||
    connections.some(({ id, label }) => !isGitHubConnectionId(id) || !label.trim()) ||
    new Set(connections.map(({ id }) => id)).size !== connections.length
  )
    throw new ProtocolError('invalid GitHub connection inventory');
  return connections.map((row): GitHubConnection => ({
    id: row.id,
    label: row.label,
    granted_scopes: row.reported_scopes,
    observedScopes: row.observed_scopes,
    state: row.state,
    account:
      row.account && /^[A-Za-z0-9_-]{1,100}$/.test(row.account.login)
        ? { login: row.account.login, accountKey: row.account.account_key || undefined }
        : undefined,
    manage_url:
      manageUrl && row.manage_url
        ? githubManagementUrl(row.manage_url, row.id, manageUrl)
        : undefined,
  }));
}

export function parseGitHubConnectionReport(
  value: unknown,
  owner: string,
  requestedTarget: ConnectionTarget,
): GitHubConnectionReport {
  try {
    const response = record(value);
    if (!owner || response.owner !== owner) return { kind: 'unavailable' };
    const { ux_v1: facts } = repositoryAccessProjection(response);
    if (!facts) return { ...parseGitHubInventory(response, owner), source: 'legacy' };
    if (!sameTarget(requestedTarget, facts.target)) return { kind: 'unavailable' };

    // The report supplies the server-configured NyxID root. If both versions
    // supply it, they must agree before either root or its child links are used.
    const projectedRoot = facts.actions.manage_url && githubManagementUrl(facts.actions.manage_url);
    const legacyRoot = parseGitHubInventory(response, owner).manageUrl;
    const manageUrl = !legacyRoot || projectedRoot === legacyRoot ? projectedRoot : undefined;
    const fields = {
      source: 'projection' as const,
      manageUrl,
      binding: facts.binding,
      assessment: facts.assessment,
      canPreview: facts.actions.can_preview,
      canApproveExactConnection: facts.actions.can_approve_exact_connection,
    };
    return facts.inventory.status === 'complete'
      ? { ...fields, kind: 'available', rows: projectedRows(facts, manageUrl) }
      : { ...fields, kind: facts.inventory.status };
  } catch (error) {
    if (!(error instanceof ProtocolError)) throw error;
    return { kind: 'unavailable' };
  }
}
