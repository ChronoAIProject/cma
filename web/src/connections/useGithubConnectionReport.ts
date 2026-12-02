import { useEffect, useState } from 'react';
import {
  readRepositoryConnections,
  type ConnectionTarget,
  type GitHubScopeRequest,
} from './client';
import {
  parseGitHubConnectionReport,
  type GitHubConnectionReport,
} from './githubConnectionProjection';

const loading: GitHubConnectionReport = { kind: 'loading' };

export function useGithubConnectionReport(
  owner: string | undefined,
  target: ConnectionTarget,
  scope?: GitHubScopeRequest,
) {
  const [revision, setRevision] = useState(0);
  const key = JSON.stringify([owner, target, scope, revision]);
  const [result, setResult] = useState<{ key: string; report: GitHubConnectionReport }>();
  useEffect(() => {
    if (!owner) return;
    const controller = new AbortController();
    void (async () => {
      let report: GitHubConnectionReport;
      try {
        const raw = await readRepositoryConnections(target, controller.signal, scope);
        report = parseGitHubConnectionReport(raw, owner, target);
      } catch {
        report = { kind: 'unavailable' };
      }
      if (!controller.signal.aborted) setResult({ key, report });
    })();
    return () => controller.abort();
  }, [key, owner, target, scope]);
  return {
    report: result?.key === key ? result.report : loading,
    refresh: () => setRevision((previous) => previous + 1),
  };
}
