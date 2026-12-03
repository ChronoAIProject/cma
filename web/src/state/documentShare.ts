import { parseRoute } from '../routing/routes';
import { SIGN_OUT_NOTICE_KEY } from './authRecovery';
import { browserStorage, documentShareHandoffPrefix, ownedTabStorage } from './persisted';

const lifetime = 30 * 60 * 1000;
let verifiedOwner: string | undefined;
const refusedRemovals = new Set<string>();

interface Handoff {
  readonly token: string;
  readonly owner: string | null;
  readonly expiresAt: number;
  readonly signOutNotice: string | null;
}

export const validDocumentShareToken = (value: string | null): value is string =>
  value !== null && /^[a-f0-9]{64}$/.test(value);

function decode(raw: string | null, notice: string | null): Handoff | undefined {
  if (raw === null) return undefined;
  const record: unknown = JSON.parse(raw);
  if (
    record &&
    typeof record === 'object' &&
    'token' in record &&
    typeof record.token === 'string' &&
    validDocumentShareToken(record.token) &&
    'owner' in record &&
    (record.owner === null || typeof record.owner === 'string') &&
    'expiresAt' in record &&
    typeof record.expiresAt === 'number' &&
    Number.isFinite(record.expiresAt) &&
    record.expiresAt > Date.now() &&
    'signOutNotice' in record &&
    record.signOutNotice === notice
  ) {
    return {
      token: record.token,
      owner: record.owner,
      expiresAt: record.expiresAt,
      signOutNotice: notice,
    };
  }
  return undefined;
}

function signOutNotice() {
  return browserStorage().getItem(SIGN_OUT_NOTICE_KEY);
}

function fragmentToken(id: string): string | undefined {
  const route = parseRoute(window.location.pathname);
  if (route.kind !== 'document' || route.documentId !== id) return undefined;
  const value = new URLSearchParams(window.location.hash.slice(1)).get('token');
  return validDocumentShareToken(value) ? value : undefined;
}

function clearFragment() {
  const { pathname, search } = window.location;
  window.history.replaceState(window.history.state, '', pathname + search);
}

function writeHandoff(storage: Storage, key: string, handoff: Handoff) {
  storage.setItem(key, JSON.stringify(handoff));
  refusedRemovals.delete(key);
}

function removeHandoff(storage: Storage, key: string) {
  refusedRemovals.add(key);
  storage.removeItem(key);
  refusedRemovals.delete(key);
}

/** Establish the next owner's authority before mounting any document reads. */
export function retainDocumentShareOwner(owner?: string) {
  if (verifiedOwner === owner) return;
  const previous = verifiedOwner;
  verifiedOwner = owner;
  if (!owner) return;
  try {
    const storage = ownedTabStorage();
    const notice = signOutNotice();
    const keys = Array.from({ length: storage.length }, (_, index) => storage.key(index));
    for (const key of keys) {
      if (!key?.startsWith(documentShareHandoffPrefix)) continue;
      let handoff: Handoff | undefined;
      try {
        handoff = decode(storage.getItem(key), notice);
      } catch {
        // A malformed record has no owner and is removed with the other invalid records.
      }
      try {
        if (
          refusedRemovals.has(key) ||
          !handoff ||
          (handoff.owner !== owner && handoff.owner !== null)
        ) {
          removeHandoff(storage, key);
        } else if (handoff.owner === null) {
          if (previous === undefined) writeHandoff(storage, key, { ...handoff, owner });
          else removeHandoff(storage, key);
        }
      } catch {
        console.warn('Could not update a saved document share handoff.');
      }
    }
  } catch {
    console.warn('Could not verify saved document share handoffs.');
  }
}

/** Put fresh link authority in tab storage before leaving for sign-in. */
export function retainDocumentShareForSignIn(id: string) {
  const token = fragmentToken(id);
  if (!token) return;
  try {
    writeHandoff(ownedTabStorage(), documentShareHandoffPrefix + id, {
      token,
      owner: verifiedOwner ?? null,
      expiresAt: Date.now() + lifetime,
      signOutNotice: signOutNotice(),
    });
    clearFragment();
  } catch {
    throw new Error('Allow session storage, then reopen the document link to sign in.');
  }
}

export function claimDocumentShareToken(id: string, viewer: string): string | undefined {
  if (viewer !== verifiedOwner) return undefined;
  const key = documentShareHandoffPrefix + id;
  const token = fragmentToken(id);
  if (token) {
    clearFragment();
    try {
      writeHandoff(ownedTabStorage(), key, {
        token,
        owner: viewer,
        expiresAt: Date.now() + lifetime,
        signOutNotice: signOutNotice(),
      });
    } catch {
      console.warn('Could not save the document share handoff for reload.');
    }
    return token;
  }
  if (refusedRemovals.has(key)) return undefined;
  try {
    const handoff = decode(ownedTabStorage().getItem(key), signOutNotice());
    return handoff?.owner === viewer ? handoff.token : undefined;
  } catch {
    console.warn('Could not verify a saved document share handoff.');
    return undefined;
  }
}
