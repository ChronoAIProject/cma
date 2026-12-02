import { useConcurrentCommands } from '../data/command';
import { useResourceAuthority } from '../data/resourceQuery';
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { AgentDraft } from './draft';
import {
  attachmentLimit,
  attachmentSizeLimit,
  type DraftAttachment,
  type UploadAttachment,
} from './attachments';

const interruptedUpload = 'Upload interrupted. Retry to continue.';
type SelectedAttachment = Extract<DraftAttachment, { file: File }>;

function cancelUploads(active: Map<string, { cancel: () => void }>) {
  const requests = [...active.values()];
  active.clear();
  for (const request of requests) request.cancel();
}

function mergePickedFiles(
  items: readonly DraftAttachment[],
  picked: readonly { readonly key: string; readonly file: File }[],
): readonly DraftAttachment[] {
  const next = [...items];
  for (const { key, file } of picked) {
    const index = next.findIndex(
      (item) =>
        item.status === 'reselect' &&
        item.description.name === file.name &&
        item.description.size === file.size &&
        item.description.mediaType === file.type,
    );
    const original = next[index];
    if (original === undefined) {
      next.push({ key, file, status: 'queued' });
    } else {
      // An interrupted request may have stored the file before losing its receipt.
      next[index] = { key: original.key, file, status: 'queued' };
    }
  }
  return next;
}

/** Two uploads at a time; each retry keeps the same logical upload identity. */
export function useComposerAttachments(
  draft: AgentDraft | undefined,
  upload: UploadAttachment | undefined,
  enabled: boolean,
) {
  const [local, setLocal] = useState<readonly DraftAttachment[]>([]);
  const items = draft?.attachments ?? local;
  const setItems = draft?.setAttachments ?? setLocal;
  const [notice, setNotice] = useState<{ readonly message: string }>();
  const startUpload = useConcurrentCommands();
  const { enabled: authorityReady } = useResourceAuthority();
  const active = useRef(new Map<string, { cancel: () => void }>());

  useEffect(() => {
    if (notice === undefined) return;
    const timer = window.setTimeout(() => setNotice(undefined), 5000);
    return () => window.clearTimeout(timer);
  }, [notice]);

  const dismissError = useCallback(() => setNotice(undefined), []);

  useLayoutEffect(() => {
    const pending = active.current;
    // The setter belongs to the owner and Agent that supplied the draft.
    return () => cancelUploads(pending);
  }, [setItems]);

  useEffect(() => {
    for (const [key, request] of active.current) {
      const item = items.find((entry) => entry.key === key);
      if (!item || item.status === 'ready' || item.status === 'error') {
        active.current.delete(key);
        if (!item) request.cancel();
      }
    }
    if (!enabled || upload === undefined) {
      cancelUploads(active.current);
      return;
    }
    // A remounted composer can retain a draft whose previous request was interrupted.
    const interrupted = items.filter(
      (item) => item.status === 'uploading' && !active.current.has(item.key),
    );
    if (interrupted.length > 0) {
      setItems((current) =>
        current.map((item) =>
          item.file !== undefined && interrupted.some(({ key }) => key === item.key)
            ? { ...item, status: 'error', error: interruptedUpload }
            : item,
        ),
      );
      return;
    }
    if (!authorityReady) return;
    const next = items
      .filter((item) => item.status === 'queued' && !active.current.has(item.key))
      .slice(0, Math.max(0, 2 - active.current.size));
    for (const item of next) {
      if (item.file === undefined) continue;
      const file = item.file;
      const request = startUpload((signal) => upload(file, { idempotencyKey: item.key, signal }));
      active.current.set(item.key, request);
      const settle = (update: (entry: SelectedAttachment) => SelectedAttachment) => {
        if (active.current.get(item.key) !== request) return;
        // Keep completed entries registered until the draft update renders.
        if (request.signal.aborted) active.current.delete(item.key);
        setItems((current) =>
          current.map((entry) =>
            entry.key === item.key && entry.file === file && entry.status === 'uploading'
              ? update(entry)
              : entry,
          ),
        );
      };
      const interrupt = () =>
        settle((entry) => ({ ...entry, status: 'error', error: interruptedUpload }));
      setItems((current) =>
        current.map((entry) =>
          entry.key === item.key && entry.file !== undefined
            ? { ...entry, status: 'uploading' }
            : entry,
        ),
      );
      // A request that ignores abort may never settle. Free its slot at cancellation.
      if (request.signal.aborted) interrupt();
      else request.signal.addEventListener('abort', interrupt, { once: true });
      void request.result.then(
        (uploaded) => {
          request.signal.removeEventListener('abort', interrupt);
          if (request.signal.aborted) return;
          settle((entry) => ({ ...entry, status: 'ready', uploaded }));
        },
        (reason: unknown) => {
          request.signal.removeEventListener('abort', interrupt);
          if (request.signal.aborted) return;
          settle((entry) => ({
            ...entry,
            status: 'error',
            error: reason instanceof Error ? reason.message : 'Upload failed. Try again.',
          }));
        },
      );
    }
  }, [authorityReady, enabled, items, setItems, startUpload, upload]);

  const add = useCallback(
    (files: readonly File[]) => {
      if (files.length === 0) return;
      if (!enabled || upload === undefined) {
        setNotice({ message: 'Attachments are available when this sandbox is ready.' });
        return;
      }
      const limitNotice = { message: `Attach up to ${String(attachmentLimit)} files per message.` };
      if (files.length > attachmentLimit) {
        setNotice(limitNotice);
        return;
      }
      const picked = files.map((file) => ({ key: crypto.randomUUID(), file }));
      const next = mergePickedFiles(items, picked);
      if (next.length > attachmentLimit) {
        setNotice(limitNotice);
        return;
      }
      if (files.some((file) => file.size > attachmentSizeLimit)) {
        setNotice({ message: 'Each attachment must be 20 MiB or smaller.' });
        return;
      }
      setNotice(undefined);
      setItems((current) => {
        const updated = current === items ? next : mergePickedFiles(current, picked);
        return updated.length <= attachmentLimit ? updated : current;
      });
    },
    [enabled, items, setItems, upload],
  );
  const remove = (key: string) => {
    const request = active.current.get(key);
    active.current.delete(key);
    request?.cancel();
    setItems((current) => current.filter((item) => item.key !== key));
  };
  const retry = (key: string) => {
    if (!enabled) return;
    setItems((current) =>
      current.map((item) =>
        item.key === key && item.status === 'error' && item.file !== undefined
          ? { ...item, status: 'queued', error: undefined }
          : item,
      ),
    );
  };
  const accept = (submitted: readonly DraftAttachment[]) => {
    const keys = new Set(submitted.map(({ key }) => key));
    setItems((current) => current.filter((item) => !keys.has(item.key)));
  };
  return {
    items,
    error: notice?.message,
    dismissError,
    add,
    remove,
    retry,
    accept,
    blocked: items.some((item) => item.status !== 'ready'),
  };
}
