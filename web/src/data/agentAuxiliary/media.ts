import { useEffect, useMemo, useState } from 'react';
import type { AgentFilesClient } from '../../api/agentFiles';
import { useResourceAuthority } from '../resourceQuery';
import { useTransientRead } from '../transientRead';

export function useMessageMedia(
  files: AgentFilesClient,
  agentId: string,
  path: string,
  type: string,
  visible: boolean,
  attempt: number,
) {
  const start = useTransientRead();
  const { enabled } = useResourceAuthority();
  const scope = useMemo(
    () => ({ start, files, agentId, path, type, visible, attempt }),
    [start, files, agentId, path, type, visible, attempt],
  );
  const [result, setResult] = useState<{ scope: typeof scope; url?: string }>();
  useEffect(() => {
    if (!scope.visible || !enabled) return;
    const request = scope.start(undefined, (signal) =>
      scope.files.download(scope.agentId, scope.path, { signal }),
    );
    let active = true;
    let url: string | undefined;
    void request.result
      .then((blob) => {
        if (!active) return;
        url = URL.createObjectURL(new Blob([blob], { type: scope.type }));
        setResult({ scope, url });
      })
      .catch(() => {
        if (active) setResult({ scope });
      });
    return () => {
      active = false;
      request.cancel();
      if (url) URL.revokeObjectURL(url);
    };
  }, [scope, enabled]);
  const current = visible && enabled && result?.scope === scope ? result : undefined;
  return { url: current?.url, failed: current !== undefined && current.url === undefined };
}
