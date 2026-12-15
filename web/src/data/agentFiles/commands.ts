import { createRequestCancellation } from '@cma/client';
import { useCallback, useLayoutEffect, useRef } from 'react';
import { fileBase64, type AgentFileContent, type AgentFilesClient } from '../../api/agentFiles';
import { useCommand } from '../command';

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

export function useFileSaveLifetime(retained: boolean) {
  const lifetime = useRef<AbortController>(undefined);
  useLayoutEffect(() => {
    if (!retained) return;
    const request = createRequestCancellation();
    lifetime.current = request;
    return () => {
      lifetime.current = undefined;
      request.abort();
    };
  }, [retained]);
  const cancel = useCallback(() => lifetime.current?.abort(), []);
  const signal = useCallback(() => lifetime.current?.signal, []);
  return { cancel, signal };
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
