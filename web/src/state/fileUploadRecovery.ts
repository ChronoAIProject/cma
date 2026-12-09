import { tabStorage } from './persisted';
import { useState } from 'react';
import { absoluteFilePath } from '../agent/files/filePath';

export interface PendingUpload {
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

function readPendingUploads(key: string | undefined): PendingUpload[] | undefined {
  if (key === undefined) return undefined;
  try {
    const value: unknown = JSON.parse(tabStorage().getItem(key) ?? '[]');
    return Array.isArray(value) ? value.filter(isPendingUpload) : [];
  } catch {
    // Session storage can be unavailable. In that case feedback lasts in this panel.
    return undefined;
  }
}

function writePendingUploads(key: string, entries: PendingUpload[]) {
  try {
    if (entries.length === 0) tabStorage().removeItem(key);
    else tabStorage().setItem(key, JSON.stringify(entries));
  } catch {
    // Keep the current panel's recovery information when storage is unavailable.
  }
}

export function useFileUploadRecovery(viewerId: string | undefined, agentId: string) {
  const key = viewerId
    ? `cma:files:pending-upload:${JSON.stringify([viewerId, agentId])}`
    : undefined;
  const [entries, setEntries] = useState(() => readPendingUploads(key) ?? []);
  const update = (change: (records: PendingUpload[]) => PendingUpload[]) => {
    const next = change(readPendingUploads(key) ?? entries);
    setEntries(next);
    if (key !== undefined) writePendingUploads(key, next);
  };
  return { recovery: entries.at(-1), update };
}
