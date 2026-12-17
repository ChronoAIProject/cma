import { documentCreationRecoveryPrefix, tabStorage } from './persisted';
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

export function clearDocumentDrafts() {
  drafts.setState({ entries: new Map() });
}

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
  readonly unsent?: true;
  readonly status?: number;
  readonly limit?: DocumentLimit;
  readonly limitReasons?: readonly DocumentLimitReason[];
}

interface CreationSnapshot {
  readonly recovery?: CreationRecovery;
}

// The API requires a nonempty source. A newline renders as a blank document.
export const blankDocumentMarkdown = '\n';
const legacyDocumentMarkdown = '# Untitled\n';

const storageError =
  'Document creation recovery needs browser session storage. Restore it before continuing.';

function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

function decodeRecovery(value: unknown): CreationSnapshot {
  if (!isRecord(value) || (value.version !== 1 && value.version !== 2) || !isRecord(value.recovery))
    throw new Error('Invalid document creation recovery.');

  const { request, uncertain, unsent, status, limit, limitReasons } = value.recovery;
  if (
    !isRecord(request) ||
    (value.version === 2 && request.markdown !== blankDocumentMarkdown) ||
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
    (unsent !== undefined && unsent !== true) ||
    (unsent === true
      ? uncertain || status !== undefined
      : !uncertain && !documentWriteRefused(status))
  ) {
    throw new Error('Invalid document creation recovery.');
  }

  return {
    recovery: {
      // A retained idempotency key must replay its original body.
      request: {
        title: request.title,
        key: request.key,
        startedAt: request.startedAt,
        markdown: value.version === 1 ? legacyDocumentMarkdown : blankDocumentMarkdown,
      },
      uncertain,
      unsent,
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
      if (!state.recovery) {
        tabStorage().removeItem(name);
        return;
      }
      const { request, ...recovery } = state.recovery;
      const { markdown, ...identity } = request;
      const legacy = markdown === legacyDocumentMarkdown;
      tabStorage().setItem(
        name,
        JSON.stringify({
          version: legacy ? 1 : 2,
          recovery: { ...recovery, request: legacy ? identity : request },
        }),
      );
    },
    removeItem: (name) => tabStorage().removeItem(name),
  };

  // Keep legacy requests readable by the clients that originally sent them.
  return createStore<CreationSnapshot>()(
    persist(() => ({}), {
      name: documentCreationRecoveryPrefix + JSON.stringify([location.origin, viewer]),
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
