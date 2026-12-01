import type { CreationRequest } from './CreationRequestHelp';
import { documentWriteRefused, type DocumentLimit } from './documentLimits';
import { readDocumentLimitReasons, type DocumentLimitReason } from '../api/documents';

export interface CreationRecovery {
  readonly request: CreationRequest;
  readonly uncertain: boolean;
  readonly status?: number;
  readonly limit?: DocumentLimit;
  readonly limitReasons?: readonly DocumentLimitReason[];
}

const storageError =
  'Document creation recovery needs browser session storage. Restore it before continuing.';

// Document storage requires a nonempty source. A newline renders as a blank document.
export const blankDocumentMarkdown = '\n';
const legacyDocumentMarkdown = '# Untitled\n';

function storageKey(viewer: string) {
  return `cma:document-creation:${JSON.stringify([location.origin, viewer])}`;
}

export function readCreationRecovery(viewer: string): {
  recovery?: CreationRecovery;
  error?: string;
} {
  try {
    const raw = sessionStorage.getItem(storageKey(viewer));
    if (raw === null) return {};
    const { version, recovery } = JSON.parse(raw) as {
      version?: number;
      recovery?: CreationRecovery;
    };
    const request = recovery?.request;
    if (
      (version !== 1 && version !== 2) ||
      !request ||
      (version === 2 &&
        request.markdown !== blankDocumentMarkdown &&
        request.markdown !== legacyDocumentMarkdown) ||
      typeof request.title !== 'string' ||
      !request.title.length ||
      request.title.trim() !== request.title ||
      new TextEncoder().encode(request.title).length > 240 ||
      typeof request.key !== 'string' ||
      !/^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/.test(request.key) ||
      typeof request.startedAt !== 'string' ||
      new Date(request.startedAt).toISOString() !== request.startedAt ||
      typeof recovery.uncertain !== 'boolean' ||
      (recovery.status !== undefined &&
        (!Number.isInteger(recovery.status) || recovery.status < 400 || recovery.status > 599)) ||
      (recovery.limit !== undefined &&
        !(
          (recovery.limit === 'capacity' && recovery.status === 429) ||
          (recovery.limit === 'content-size' && recovery.status === 400) ||
          (recovery.limit === 'request-size' && recovery.status === 413)
        )) ||
      (!recovery.uncertain && !documentWriteRefused(recovery.status))
    ) {
      return { error: storageError };
    }
    return {
      recovery: {
        ...recovery,
        // Replaying a legacy key requires the exact original Markdown fingerprint.
        request: version === 1 ? { ...request, markdown: legacyDocumentMarkdown } : request,
        limitReasons: readDocumentLimitReasons(recovery.limitReasons),
      },
    };
  } catch {
    return { error: storageError };
  }
}

export function writeCreationRecovery(
  viewer: string,
  recovery?: CreationRecovery,
): string | undefined {
  try {
    const key = storageKey(viewer);
    if (recovery) sessionStorage.setItem(key, JSON.stringify({ version: 2, recovery }));
    else sessionStorage.removeItem(key);
  } catch {
    return storageError;
  }
}
