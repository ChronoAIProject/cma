import { useState } from 'react';
import {
  AgentFileError,
  fileBase64,
  MAX_FILE_BYTES,
  type AgentFilesClient,
} from '../../api/agentFiles';
import { absoluteFilePath } from './filePath';

interface PendingUpload {
  readonly id: string;
  readonly directory: string;
}

function isPendingUpload(value: unknown): value is PendingUpload {
  return (
    typeof value === 'object' &&
    value !== null &&
    'id' in value &&
    typeof value.id === 'string' &&
    'directory' in value &&
    typeof value.directory === 'string' &&
    absoluteFilePath(value.directory) === `/home/${value.directory}`
  );
}

function readPending(key: string | undefined): PendingUpload[] | undefined {
  if (key === undefined) return undefined;
  try {
    const value: unknown = JSON.parse(sessionStorage.getItem(key) ?? '[]');
    return Array.isArray(value) ? value.filter(isPendingUpload) : [];
  } catch {
    // Session storage can be unavailable. In that case feedback lasts in this panel.
    return undefined;
  }
}

function knownRefusal(cause: unknown) {
  return (
    cause instanceof AgentFileError &&
    [400, 401, 403, 404, 409, 413, 422, 429].includes(cause.status)
  );
}

export function useFileUpload(client: AgentFilesClient, agentId: string, viewerId?: string) {
  const key = viewerId
    ? `cma:files:pending-upload:${JSON.stringify([viewerId, agentId])}`
    : undefined;
  const [pending, setPending] = useState(() => readPending(key) ?? []);
  const update = (change: (entries: PendingUpload[]) => PendingUpload[]) => {
    const next = change(readPending(key) ?? pending);
    setPending(next);
    if (key === undefined) return;
    try {
      if (next.length === 0) sessionStorage.removeItem(key);
      else sessionStorage.setItem(key, JSON.stringify(next));
    } catch {
      // Keep the in-panel feedback if the browser rejects the write.
    }
  };
  const finish = (id: string) => update((entries) => entries.filter((entry) => entry.id !== id));
  const upload = async (
    files: readonly File[],
    directory: string,
    signal: AbortSignal,
    refresh: () => Promise<boolean>,
  ) => {
    let attempt: PendingUpload | undefined;
    let awaitingResult = false;
    try {
      for (const [index, file] of files.entries()) {
        signal.throwIfAborted();
        if (file.size > MAX_FILE_BYTES) throw new Error(`${file.name} must be 32 MiB or smaller.`);
        if (
          /[/\\]/.test(file.name) ||
          [...file.name].some((character) => character.charCodeAt(0) < 32)
        )
          throw new Error('The filename is invalid.');
        const content = fileBase64(new Uint8Array(await file.arrayBuffer()));
        signal.throwIfAborted();
        if (attempt === undefined) {
          const entry = { id: crypto.randomUUID(), directory };
          attempt = entry;
          // Another upload to this directory cannot settle an earlier attempt.
          update((entries) => [...entries, entry]);
        }
        awaitingResult = true;
        await client.write(
          agentId,
          {
            path: (directory ? `${directory}/` : '') + file.name,
            content_base64: content,
          },
          { signal },
        );
        awaitingResult = false;
        if (index + 1 < files.length) await refresh();
      }
    } catch (cause) {
      if (knownRefusal(cause)) awaitingResult = false;
      throw cause;
    } finally {
      if (attempt && !signal.aborted && !awaitingResult) finish(attempt.id);
    }
  };
  return { recovery: pending.at(-1), dismissRecovery: finish, upload };
}
