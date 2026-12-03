import { raceWithAbortSignal } from '@cma/client';
import { useConcurrentCommands } from '../data/command';
import { useQuerySession } from '../data/queryIdentity';
import { useCallback, useEffect, useRef, useState } from 'react';
import type { AgentDraft } from './draft';
import {
  attachmentLimit,
  attachmentSizeLimit,
  type DraftAttachment,
  type UploadAttachment,
} from './attachments';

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
  const { ready: canUpload } = useQuerySession();
  const active = useRef(new Map<string, { cancel: () => void }>());

  useEffect(() => {
    if (notice === undefined) return;
    const timer = window.setTimeout(() => setNotice(undefined), 5000);
    return () => window.clearTimeout(timer);
  }, [notice]);

  const dismissError = useCallback(() => setNotice(undefined), []);

  useEffect(() => {
    const pending = active.current;
    return () => {
      for (const controller of pending.values()) controller.cancel();
      pending.clear();
    };
  }, []);

  useEffect(() => {
    for (const [key] of active.current) {
      const item = items.find((entry) => entry.key === key);
      if (!item || item.status === 'ready' || item.status === 'error') active.current.delete(key);
    }
    if (!enabled || upload === undefined) {
      for (const controller of active.current.values()) controller.cancel();
      active.current.clear();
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
            ? { ...item, status: 'error', error: 'Upload interrupted. Retry to continue.' }
            : item,
        ),
      );
      return;
    }
    if (!canUpload) return;
    const next = items
      .filter((item) => item.status === 'queued' && !active.current.has(item.key))
      .slice(0, Math.max(0, 2 - active.current.size));
    for (const item of next) {
      if (item.file === undefined) continue;
      const file = item.file;
      const request = startUpload((signal) =>
        raceWithAbortSignal(signal, () => upload(file, { idempotencyKey: item.key, signal })),
      );
      active.current.set(item.key, request);
      setItems((current) =>
        current.map((entry) =>
          entry.key === item.key && entry.file !== undefined
            ? { ...entry, status: 'uploading' }
            : entry,
        ),
      );
      void request.result.then(
        (uploaded) => {
          if (active.current.get(item.key) !== request || request.signal.aborted) return;
          setItems((current) =>
            current.map((entry) =>
              entry.key === item.key ? { ...entry, status: 'ready', uploaded } : entry,
            ),
          );
        },
        (reason: unknown) => {
          if (active.current.get(item.key) !== request) return;
          const error = request.signal.aborted
            ? 'Upload interrupted. Retry to continue.'
            : reason instanceof Error
              ? reason.message
              : 'Upload failed. Try again.';
          setItems((current) =>
            current.map((entry) =>
              entry.key === item.key && entry.file !== undefined
                ? {
                    ...entry,
                    status: 'error',
                    error,
                  }
                : entry,
            ),
          );
        },
      );
    }
  }, [canUpload, enabled, items, setItems, startUpload, upload]);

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
    active.current.get(key)?.cancel();
    active.current.delete(key);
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
