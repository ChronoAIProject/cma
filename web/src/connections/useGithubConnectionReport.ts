import { useEffect, useState } from 'react';
import { readRepositoryConnections, type ConnectionTarget } from './client';
import { parseGitHubInventory } from './githubConnectionSchema';
import type { GitHubConnectionReport } from './githubConnectionPresenter';

export function useGithubConnectionReport(owner: string, target: ConnectionTarget) {
  const [report, setReport] = useState<GitHubConnectionReport>({ kind: 'loading' });
  const [revision, setRevision] = useState(0);
  useEffect(() => {
    const controller = new AbortController();
    void (async () => {
      try {
        const raw = await readRepositoryConnections(target, controller.signal);
        if (!controller.signal.aborted) setReport(parseGitHubInventory(raw, owner));
      } catch {
        if (!controller.signal.aborted) setReport({ kind: 'unavailable' });
      }
    })();
    return () => controller.abort();
  }, [target, owner, revision]);
  return {
    report,
    refresh() {
      setReport({ kind: 'loading' });
      setRevision((previous) => previous + 1);
    },
  };
}
