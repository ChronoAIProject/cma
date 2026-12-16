import { createRequestCancellation } from '@cma/client';
import { useEffect, useState } from 'react';
import { AgentFileError, type AgentFileContent } from '../../api/agentFiles';
import type { useAgentFileReads } from '../../data/agentFiles/reads';
import { isAccessDeniedError } from './fileAccessState';

type ReadCheck = {
  readonly original: AgentFileContent;
  readonly phase: 'checking' | 'retry' | 'read_only';
};

export function useFileSaveReadAccess({
  active,
  content,
  reads,
  onReadDenied,
}: {
  readonly active: boolean;
  readonly content: AgentFileContent | undefined;
  readonly reads: ReturnType<typeof useAgentFileReads>;
  readonly onReadDenied: (cause: AgentFileError) => void;
}) {
  const [check, setCheck] = useState<ReadCheck>();
  const current = check?.original === content ? check : undefined;
  useEffect(() => {
    if (!active || current?.phase !== 'checking') return;
    const { original } = current;
    const request = createRequestCancellation();
    const readOnly = () => setCheck({ original, phase: 'read_only' });
    void reads.content(original.path, request.signal).then(
      () => {
        if (!request.signal.aborted) readOnly();
      },
      (cause: unknown) => {
        if (request.signal.aborted) return;
        if (isAccessDeniedError(cause)) onReadDenied(cause);
        else if (cause instanceof AgentFileError && cause.code === 'file_not_found') readOnly();
        else setCheck({ original, phase: 'retry' });
      },
    );
    return () => request.abort();
  }, [active, current, reads, onReadDenied]);
  const verify = (original: AgentFileContent) => setCheck({ original, phase: 'checking' });
  return {
    verify,
    conceal: current?.phase === 'checking' || current?.phase === 'retry',
    readOnly: current !== undefined,
    retry: current?.phase === 'retry' ? () => verify(current.original) : undefined,
  };
}
