import {
  AgentFileError,
  fileBase64,
  MAX_FILE_BYTES,
  type AgentFilesClient,
} from '../../api/agentFiles';
import { useFileUploadRecovery, type PendingUpload } from '../../state/fileUploadRecovery';

function knownRefusal(cause: unknown) {
  return (
    cause instanceof AgentFileError &&
    [400, 401, 403, 404, 409, 413, 422, 429].includes(cause.status)
  );
}

export function useFileUpload(client: AgentFilesClient, agentId: string, viewerId?: string) {
  const { recovery, update } = useFileUploadRecovery(viewerId, agentId);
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
  return { recovery, dismissRecovery: finish, upload };
}
