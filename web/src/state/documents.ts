import { tabStorage } from './persisted';
import { persist, type PersistStorage } from 'zustand/middleware';
import { createStore } from 'zustand/vanilla';
import { readDocumentLimitReasons, type DocumentLimitReason } from '../api/documents';
import type { CreationRequest } from '../documents/CreationRequestHelp';
import {
  documentWriteRefused,
  type DocumentLimit,
  type DocumentRefusal,
} from '../documents/documentLimits';

export interface DocumentSaveIntent {
  readonly key: string;
  readonly body: { title: string; markdown: string; expected_revision: number };
}
export interface DocumentDraft {
  readonly title: string;
  readonly markdown: string;
  readonly sourceRevision: number;
  readonly saveIntent?: DocumentSaveIntent;
  readonly limit?: DocumentRefusal;
}
// The document must revalidate owner access before it reads this in-memory draft.
const drafts = createStore(() => ({ entries: new Map<string, DocumentDraft>() }));
const draftKey = (viewer: string, id: string) => JSON.stringify([viewer, id]);

export function documentDraft(viewer: string, id: string) {
  return drafts.getState().entries.get(draftKey(viewer, id));
}

export function retainDocumentDraft(viewer: string, id: string, draft?: DocumentDraft) {
  const key = draftKey(viewer, id);
  drafts.setState(({ entries }) => {
    const next = new Map(entries);
    next.delete(key);
    if (draft) next.set(key, draft);
    const oldest = next.keys().next();
    if (next.size > 20 && !oldest.done) next.delete(oldest.value);
    return { entries: next };
  });
}

export interface CreationRecovery {
  readonly request: CreationRequest;
  readonly uncertain: boolean;
  readonly status?: number;
  readonly limit?: DocumentLimit;
  readonly limitReasons?: readonly DocumentLimitReason[];
}

interface CreationSnapshot {
  readonly recovery?: CreationRecovery;
}

const storageError =
  'Document creation recovery needs browser session storage. Restore it before continuing.';

function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

function decodeRecovery(value: unknown): CreationSnapshot {
  if (!isRecord(value) || value.version !== 1 || !isRecord(value.recovery))
    throw new Error('Invalid document creation recovery.');

  const { request, uncertain, status, limit, limitReasons } = value.recovery;
  if (
    !isRecord(request) ||
    typeof request.title !== 'string' ||
    !request.title.length ||
    request.title.trim() !== request.title ||
    new TextEncoder().encode(request.title).length > 240 ||
    typeof request.key !== 'string' ||
    !/^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/.test(request.key) ||
    typeof request.startedAt !== 'string' ||
    new Date(request.startedAt).toISOString() !== request.startedAt ||
    typeof uncertain !== 'boolean' ||
    (status !== undefined &&
      (typeof status !== 'number' || !Number.isInteger(status) || status < 400 || status > 599)) ||
    (limit !== undefined &&
      !(
        (limit === 'capacity' && status === 429) ||
        (limit === 'content-size' && status === 400) ||
        (limit === 'request-size' && status === 413)
      )) ||
    (!uncertain && !documentWriteRefused(status))
  ) {
    throw new Error('Invalid document creation recovery.');
  }

  return {
    recovery: {
      request: { title: request.title, key: request.key, startedAt: request.startedAt },
      uncertain,
      status,
      limit,
      limitReasons: readDocumentLimitReasons(limitReasons),
    },
  };
}

function creationStore(viewer: string, skipHydration = false) {
  const storage: PersistStorage<CreationSnapshot> = {
    getItem(name) {
      const raw = tabStorage().getItem(name);
      return raw === null ? null : { state: decodeRecovery(JSON.parse(raw)) };
    },
    setItem(name, { state }) {
      if (state.recovery) tabStorage().setItem(name, JSON.stringify({ version: 1, ...state }));
      else tabStorage().removeItem(name);
    },
    removeItem: (name) => tabStorage().removeItem(name),
  };

  // Use the existing versioned session record as the backing format for rollback.
  return createStore<CreationSnapshot>()(
    persist(() => ({}), {
      name: `cma:document-creation:${JSON.stringify([location.origin, viewer])}`,
      storage,
      skipHydration,
    }),
  );
}

export function readCreationRecovery(
  viewer: string,
): CreationSnapshot & { readonly error?: string } {
  const store = creationStore(viewer);
  return store.persist.hasHydrated() ? store.getState() : { error: storageError };
}

export function writeCreationRecovery(
  viewer: string,
  recovery?: CreationRecovery,
): string | undefined {
  try {
    creationStore(viewer, true).setState({ recovery });
  } catch {
    return storageError;
  }
}

const sharePrefix = 'cma:document-share:';
export const validDocumentShareToken = (value: string | null): value is string =>
  value !== null && /^[a-f0-9]{64}$/.test(value);

export function readDocumentShareToken(id: string): string | undefined {
  const fragment = new URLSearchParams(window.location.hash.slice(1)).get('token');
  if (validDocumentShareToken(fragment)) return fragment;
  try {
    const stored: unknown = JSON.parse(tabStorage().getItem(sharePrefix + id) ?? 'null');
    if (
      stored &&
      typeof stored === 'object' &&
      'token' in stored &&
      typeof stored.token === 'string' &&
      validDocumentShareToken(stored.token) &&
      'expiresAt' in stored &&
      typeof stored.expiresAt === 'number' &&
      stored.expiresAt > Date.now()
    )
      return stored.token;
  } catch {
    /* A blocked store does not grant access. */
  }
  return undefined;
}

/** Bearer authority stays in this tab, never in OAuth URLs, server queries or referrers. */
export function retainDocumentShareToken(id: string, requireStorage = false): string | undefined {
  const token = readDocumentShareToken(id);
  if (!token) return undefined;
  try {
    tabStorage().setItem(
      sharePrefix + id,
      JSON.stringify({ token, expiresAt: Date.now() + 30 * 60 * 1000 }),
    );
  } catch {
    if (requireStorage)
      throw new Error('Allow session storage, then reopen the document link to sign in.');
  }
  if (window.location.hash.startsWith('#token='))
    window.history.replaceState(
      window.history.state,
      '',
      window.location.pathname + window.location.search,
    );
  return token;
}
