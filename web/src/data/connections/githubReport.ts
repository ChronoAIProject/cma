import {
  readRepositoryConnections,
  type ConnectionTarget,
  type GitHubScopeRequest,
} from '../../connections/client';
import {
  parseGitHubConnectionReport,
  type GitHubConnectionReport,
} from '../../connections/githubConnectionProjection';
import { useQuerySession } from '../queryIdentity';
import { useResourceQueryClient } from '../resourceQuery';
import { useAuthorizedQuery } from '../useAuthorizedQuery';

const loading: GitHubConnectionReport = { kind: 'loading' };
const unavailable: GitHubConnectionReport = { kind: 'unavailable' };

export function useGithubConnectionReport(
  owner: string | undefined,
  target: ConnectionTarget,
  scope?: GitHubScopeRequest,
) {
  const { epoch } = useQuerySession();
  const client = useResourceQueryClient();
  const { state, reload } = useAuthorizedQuery(
    {
      identity: owner ? { userId: owner, authEpoch: epoch } : undefined,
      key: [
        'github-connection-report',
        JSON.stringify(target),
        scope?.github_operation ?? null,
        scope?.github_connection_id ?? null,
      ],
      retryWhen: (error) => error.isRetryable,
      read: owner
        ? async (signal) => {
            const result = await readRepositoryConnections(target, signal, scope);
            return { value: parseGitHubConnectionReport(result, owner, target) };
          }
        : undefined,
    },
    client,
  );
  return {
    report:
      state.status === 'ready' ? state.value : state.status === 'error' ? unavailable : loading,
    refresh: reload,
  };
}
