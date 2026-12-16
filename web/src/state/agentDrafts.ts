import {
  restoreAttachments,
  storeAttachments,
  type StoredAttachment,
} from '../agent/draftAttachments';
import {
  attachmentMarker,
  splitAttachmentMessage,
  type DraftAttachment,
  type MessageAttachment,
} from '../agent/attachments';
import { tabStorage } from './persisted';

export const agentDraftPrefix = 'cma:agent-draft:';
export const draftTextLimit = 256 * 1024;
export const draftStorageLimit = 1024 * 1024;
export const draftCountLimit = 6;
export type DraftStorage = Pick<Storage, 'getItem' | 'setItem' | 'removeItem' | 'key' | 'length'>;
export interface DraftValue {
  readonly revision: string;
  readonly content: string;
  readonly attachments: readonly DraftAttachment[];
  readonly commandKey?: string;
}
export interface QueuedDraftScope {
  readonly owner: string;
  readonly agentId: string;
}
export interface QueuedDraftValue extends DraftValue {
  readonly keptFiles: readonly MessageAttachment[];
}
interface StoredDraft {
  readonly version: 1;
  readonly owner: string;
  readonly agentId: string;
  readonly revision: string;
  readonly text: string;
  readonly attachments: readonly StoredAttachment[];
  readonly keptFiles?: readonly MessageAttachment[];
  readonly commandKey?: string;
}
export const emptyDraft: DraftValue = { revision: '', content: '', attachments: [] };
export const draftReadError =
  'Your saved Agent draft could not be recovered. Restore browser session storage and retry recovery, or discard the saved draft. Copy any current text first.';
export const draftWriteError =
  'Your draft was not saved to this browser. Copy your text, then restore session storage or free space in your other Agent drafts and retry saving.';
type DraftListener = (owner: string, agentId?: string, revision?: string, error?: string) => void;
const listeners = new Set<DraftListener>();
const pendingAgentCleanup = new Set<string>();
const cleanupSuffix = ',"cleanup",true]';

export function subscribeDrafts(listener: DraftListener) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
export function agentDraftKey(owner: string, agentId: string) {
  return `${agentDraftPrefix}${JSON.stringify([location.origin, owner, agentId])}`;
}
function bytes(value: string) {
  return new TextEncoder().encode(value).length;
}
function keys(storage: DraftStorage) {
  return Array.from({ length: storage.length }, (_, index) => storage.key(index)).filter(
    (key): key is string => key?.startsWith(agentDraftPrefix) === true,
  );
}
function scopedKeys({ owner, agentId }: QueuedDraftScope, storage: DraftStorage) {
  const prefix = agentDraftKey(owner, agentId).slice(0, -1);
  return keys(storage).filter((key) => key === prefix + ']' || key.startsWith(prefix + ','));
}

export function queuedDraftKey(scope: QueuedDraftScope, responseId: string, commandId: string) {
  return (
    agentDraftPrefix +
    JSON.stringify([
      location.origin,
      scope.owner,
      scope.agentId,
      'queued',
      responseId,
      commandId,
      crypto.randomUUID(),
    ])
  );
}

function queuedPrefix({ owner, agentId }: QueuedDraftScope) {
  return agentDraftKey(owner, agentId).slice(0, -1) + ',"queued",';
}

function cleanupKey(owner: string, agentId: string) {
  return agentDraftKey(owner, agentId).slice(0, -1) + cleanupSuffix;
}

export function agentDraftCleanupPending(owner: string, agentId: string, storage?: DraftStorage) {
  const key = cleanupKey(owner, agentId);
  return pendingAgentCleanup.has(key) || (storage ?? tabStorage()).getItem(key) !== null;
}

export function readQueuedDrafts(scope: QueuedDraftScope) {
  requireDraftIdentity();
  const storage = tabStorage();
  if (agentDraftCleanupPending(scope.owner, scope.agentId, storage))
    return { drafts: [], unreadable: false };
  const prefix = queuedPrefix(scope);
  const drafts: { key: string; value: QueuedDraftValue }[] = [];
  let unreadable = false;
  for (const key of scopedKeys(scope, storage)) {
    if (!key.startsWith(prefix)) continue;
    try {
      const raw = storage.getItem(key)!;
      const value = parseAgentDraft(raw, scope.owner, scope.agentId);
      const files: unknown = JSON.parse(raw).keptFiles;
      const keptFiles = splitAttachmentMessage(attachmentMarker + JSON.stringify(files))?.files;
      unreadable ||= files !== undefined && keptFiles === undefined;
      drafts.push({ key, value: { ...value, keptFiles: keptFiles ?? [] } });
    } catch {
      unreadable = true;
    }
  }
  return { drafts, unreadable };
}

export function writeQueuedDraft(
  scope: QueuedDraftScope,
  key: string,
  revision: string | undefined,
  value?: QueuedDraftValue,
) {
  requireDraftIdentity();
  if (!key.startsWith(queuedPrefix(scope))) throw new Error(draftWriteError);
  const { owner, agentId } = scope;
  const storage = tabStorage();
  if (agentDraftCleanupPending(owner, agentId, storage)) throw new Error(draftWriteError);
  const previous = storage.getItem(key);
  if (previous === null && value === undefined) return;
  if (
    (previous === null ? undefined : parseAgentDraft(previous, owner, agentId).revision) !==
    revision
  )
    throw new Error(draftWriteError);
  if (value) saveDraft(owner, agentId, key, value, storage, value.keptFiles);
  else storage.removeItem(key);
}
export function clearConfirmedQueuedDraft(
  scope: QueuedDraftScope,
  responseId: string,
  commandId: string,
  revision: string,
  storage: DraftStorage,
) {
  const { owner, agentId } = scope;
  if (agentDraftCleanupPending(owner, agentId, storage)) return;
  const target = queuedPrefix(scope) + JSON.stringify([responseId, commandId]).slice(1, -1) + ',';
  for (const key of scopedKeys(scope, storage)) {
    if (!key.startsWith(target)) continue;
    const raw = storage.getItem(key);
    if (raw === null) continue;
    let savedRevision: string;
    try {
      savedRevision = parseAgentDraft(raw, owner, agentId).revision;
    } catch {
      continue;
    }
    if (savedRevision !== revision) continue;
    storage.removeItem(key);
    for (const notify of listeners) notify(owner, agentId, revision);
    return;
  }
}

export function parseAgentDraft(raw: string, owner: string, agentId: string): DraftValue {
  if (bytes(raw) > draftStorageLimit) throw new Error(draftReadError);
  const row = JSON.parse(raw) as StoredDraft | null;
  if (
    !row ||
    row.version !== 1 ||
    row.owner !== owner ||
    row.agentId !== agentId ||
    typeof row.revision !== 'string' ||
    !row.revision ||
    row.revision.length > 256 ||
    typeof row.text !== 'string' ||
    bytes(row.text) > draftTextLimit ||
    (row.commandKey !== undefined &&
      (typeof row.commandKey !== 'string' || !row.commandKey || row.commandKey.length > 256))
  )
    throw new Error(draftReadError);
  return {
    revision: row.revision,
    content: row.text,
    attachments: restoreAttachments(row.attachments, agentId),
    commandKey: row.commandKey,
  };
}
export function readAgentDraft(
  owner: string,
  agentId: string,
  storage: DraftStorage = tabStorage(),
): DraftValue {
  if (agentDraftCleanupPending(owner, agentId, storage)) return emptyDraft;
  const raw = storage.getItem(agentDraftKey(owner, agentId));
  return raw === null ? emptyDraft : parseAgentDraft(raw, owner, agentId);
}
export function saveAgentDraft(
  owner: string,
  agentId: string,
  value: DraftValue,
  storage: DraftStorage = tabStorage(),
) {
  if (agentDraftCleanupPending(owner, agentId, storage)) throw new Error(draftWriteError);
  const key = agentDraftKey(owner, agentId);
  if (value.content === '' && value.attachments.length === 0) {
    storage.removeItem(key);
    return;
  }
  saveDraft(owner, agentId, key, value, storage);
}

function saveDraft(
  owner: string,
  agentId: string,
  key: string,
  value: DraftValue,
  storage: DraftStorage,
  keptFiles?: readonly MessageAttachment[],
) {
  if (!owner || !agentId || bytes(value.content) > draftTextLimit) throw new Error(draftWriteError);
  const record: StoredDraft = {
    version: 1,
    owner,
    agentId,
    revision: value.revision,
    text: value.content,
    attachments: storeAttachments(value.attachments),
    ...(keptFiles?.length ? { keptFiles } : {}),
    ...(value.commandKey === undefined ? {} : { commandKey: value.commandKey }),
  };
  const raw = JSON.stringify(record);
  parseAgentDraft(raw, owner, agentId);
  // The Composer and kept edits each have a budget in the same tab store.
  const queued = keptFiles !== undefined;
  const other = keys(storage).filter(
    (entry) =>
      entry !== key && !entry.endsWith(cleanupSuffix) && entry.includes(',"queued",') === queued,
  );
  const total = other.reduce(
    (size, entry) => size + bytes(entry) + bytes(storage.getItem(entry) ?? ''),
    bytes(key) + bytes(raw),
  );
  if (other.length >= draftCountLimit || total > draftStorageLimit)
    throw new Error(draftWriteError);
  storage.setItem(key, raw);
}
export function removeAgentDraft(
  owner: string,
  agentId: string,
  storage: DraftStorage = tabStorage(),
) {
  if (agentDraftCleanupPending(owner, agentId, storage)) throw new Error(draftWriteError);
  storage.removeItem(agentDraftKey(owner, agentId));
}

/** Import only into a readable empty destination; existing drafts are never replaced. */
export function importEmptyAgentDraft(
  owner: string,
  agentId: string,
  content: string,
  current: () => boolean,
  storage: DraftStorage = tabStorage(),
): DraftValue | undefined {
  const empty = (value: DraftValue) =>
    !value.content && value.attachments.length === 0 && !value.commandKey;
  if (!content || !current() || !empty(readAgentDraft(owner, agentId, storage))) return;
  const value: DraftValue = { revision: crypto.randomUUID(), content, attachments: [] };
  if (!current() || !empty(readAgentDraft(owner, agentId, storage))) return;
  saveAgentDraft(owner, agentId, value, storage);
  const saved = readAgentDraft(owner, agentId, storage);
  if (
    !current() ||
    saved.revision !== value.revision ||
    saved.content !== content ||
    saved.attachments.length !== 0 ||
    saved.commandKey !== undefined
  )
    throw new Error(draftWriteError);
  return saved;
}
export function clearOwnerDrafts(owner: string, storage: DraftStorage = tabStorage()) {
  // Invalidate mounted callbacks even when the browser refuses deletion.
  for (const notify of listeners) notify(owner);
  for (const key of keys(storage)) {
    let identity: unknown;
    try {
      identity = JSON.parse(key.slice(agentDraftPrefix.length));
    } catch {
      storage.removeItem(key);
      continue;
    }
    if (Array.isArray(identity) && identity[1] === owner) storage.removeItem(key);
  }
}

export function clearAgentDrafts(owner: string, agentId: string) {
  const marker = cleanupKey(owner, agentId);
  const firstAttempt = !pendingAgentCleanup.has(marker);
  pendingAgentCleanup.add(marker);
  if (firstAttempt) {
    for (const notify of listeners) notify(owner, agentId);
  }

  const storage = tabStorage();
  try {
    for (const key of scopedKeys({ owner, agentId }, storage)) {
      if (key !== marker) storage.removeItem(key);
    }
    if (storage.getItem(marker) !== null) storage.removeItem(marker);
  } catch (error) {
    // Keep a tombstone across reloads even if deletion is temporarily unavailable.
    storage.setItem(marker, '1');
    throw error;
  }
  pendingAgentCleanup.delete(marker);
}
export function acceptDraftCommand(
  owner: string,
  agentId: string,
  commandKey: string,
  storage: DraftStorage,
) {
  let value: DraftValue | undefined;
  try {
    value = readAgentDraft(owner, agentId, storage);
    if (value.commandKey !== commandKey) return;
    removeAgentDraft(owner, agentId, storage);
    for (const notify of listeners) notify(owner, agentId, value.revision);
  } catch {
    if (value?.commandKey === commandKey)
      for (const notify of listeners)
        notify(
          owner,
          agentId,
          value.revision,
          'Your message was accepted, but its saved draft could not be removed. Restore browser storage and retry draft storage before reloading.',
        );
  }
}

const marker = 'cma:agent-draft-owner';
let isolated = true;
let cleanupRequired = false;

export function requireDraftIdentity() {
  if (!isolated)
    throw new Error(
      'Agent draft storage could not be isolated. Restore browser storage and sign in again.',
    );
}

/** Only confirmed identity transitions call this; temporary read errors preserve storage. */
export function retainAgentDraftOwner(owner?: string) {
  if (!owner) cleanupRequired = true;
  try {
    const storage = tabStorage();
    const previous = tabStorage().getItem(marker);
    cleanupRequired ||= previous !== null && previous !== owner;
    if (owner && previous === owner && !cleanupRequired) {
      isolated = true;
      return;
    }
    const keys = Array.from({ length: storage.length }, (_, index) => storage.key(index)).filter(
      (key): key is string => key?.startsWith(agentDraftPrefix) === true,
    );
    // Retry interrupted logout cleanup before exposing a later owner's drafts.
    if (cleanupRequired && (previous !== null || keys.length > 0)) storage.setItem(marker, '');
    if (cleanupRequired && previous) clearOwnerDrafts(previous, storage);
    for (const key of keys) {
      let identity: unknown;
      try {
        identity = JSON.parse(key.slice(agentDraftPrefix.length));
      } catch {
        /* Malformed namespace keys cannot belong to the verified owner. */
      }
      if (cleanupRequired || !Array.isArray(identity) || identity[1] !== owner)
        storage.removeItem(key);
    }
    if (owner) storage.setItem(marker, owner);
    if (cleanupRequired) pendingAgentCleanup.clear();
    isolated = true;
    cleanupRequired = false;
  } catch {
    isolated = false;
  }
}
