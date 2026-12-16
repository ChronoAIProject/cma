import { createRequestCancellation } from '@cma/client';
import { useEffect, useEffectEvent, useState } from 'react';
import { AgentFileError, type AgentFileContent } from '../../api/agentFiles';
import type { useAgentFileReads } from '../../data/agentFiles/reads';
import { isAccessDeniedError } from './fileAccessState';

export function useFileSaveReadAccess({
  active,
  saveId,
  path,
  reads,
  onReadDenied,
  onReadConfirmed,
}: {
  readonly active: boolean;
  readonly saveId?: string;
  readonly path?: string;
  readonly reads: ReturnType<typeof useAgentFileReads>;
  readonly onReadDenied: (cause: AgentFileError) => void;
  readonly onReadConfirmed: (value?: AgentFileContent) => void;
}) {
  const [check, setCheck] = useState<{ saveId: string; phase: 'retry' | 'read_only' }>();
  const phase = check?.saveId === saveId ? check?.phase : undefined;
  const confirmRead = useEffectEvent(onReadConfirmed);
  const rejectRead = useEffectEvent(onReadDenied);
  useEffect(() => {
    if (!active || saveId === undefined || path === undefined || phase !== undefined) return;
    const request = createRequestCancellation();
    const verified = (value?: AgentFileContent) => {
      setCheck({ saveId, phase: 'read_only' });
      confirmRead(value);
    };
    void reads.content(path, request.signal).then(
      (value) => {
        if (!request.signal.aborted) verified(value);
      },
      (cause: unknown) => {
        if (request.signal.aborted) return;
        if (isAccessDeniedError(cause)) rejectRead(cause);
        else if (cause instanceof AgentFileError && cause.code === 'file_not_found') verified();
        else setCheck({ saveId, phase: 'retry' });
      },
    );
    return () => request.abort();
  }, [active, saveId, path, phase, reads]);
  return {
    conceal: saveId !== undefined && phase !== 'read_only',
    readOnly: saveId !== undefined,
    retry: phase === 'retry' ? () => setCheck(undefined) : undefined,
  };
}
