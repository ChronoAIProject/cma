import { useCallback, useLayoutEffect, useRef, useState } from 'react';
import { fileBase64, type AgentFileContent, type AgentFilesClient } from '../../api/agentFiles';
import { useCommand, useConcurrentCommands } from '../command';

export interface FileCommand {
  readonly action: (signal: AbortSignal) => Promise<void>;
  readonly lifetime: AbortSignal;
  readonly download: boolean;
}

export function useAgentFileCommand() {
  return useCommand({
    send: ({ action, lifetime }: FileCommand, { signal }) => {
      const request = AbortSignal.any([lifetime, signal]);
      request.throwIfAborted();
      return action(request);
    },
  });
}

export function useAgentFileSaveCommand(writeRevoked: boolean) {
  const start = useConcurrentCommands(undefined, { finishAdmittedOnReadRefresh: true });
  const active = useRef<{ cancel: () => void }>(undefined);
  const [isPending, setPending] = useState(false);
  const cancel = useCallback(() => active.current?.cancel(), []);
  useLayoutEffect(() => {
    if (writeRevoked) cancel();
  }, [writeRevoked, cancel]);
  const run = async (action: FileCommand['action']) => {
    const attempt = start(action);
    active.current = attempt;
    setPending(true);
    try {
      await attempt.result;
    } catch (cause) {
      if (!attempt.signal.aborted) throw cause;
    } finally {
      if (active.current === attempt) {
        active.current = undefined;
        setPending(false);
      }
    }
  };
  return { isPending, cancel, run };
}

export async function saveAgentFileText(
  client: AgentFilesClient,
  agentId: string,
  edit: { readonly path: string; readonly original: AgentFileContent; readonly text: string },
  signal: AbortSignal,
): Promise<AgentFileContent> {
  const content_base64 = fileBase64(new TextEncoder().encode(edit.text));
  const { sha256, size_bytes } = await client.write(
    agentId,
    { path: edit.path, expected_sha256: edit.original.sha256, content_base64 },
    { signal },
  );
  signal.throwIfAborted();
  if (sha256 == null || size_bytes == null)
    throw new Error('The saved file version could not be confirmed.');
  return { ...edit.original, sha256, size_bytes, content_base64 };
}
