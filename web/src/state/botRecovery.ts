import { SIGN_OUT_NOTICE_KEY } from './authRecovery';
import { browserStorage, tabStorage } from './persisted';
type RecordKind = 'creation' | 'profile';

function storageKey(kind: RecordKind, owner: string) {
  const prefix = kind === 'creation' ? 'cma:bot-creation:' : 'cma:bot-father:';
  return prefix + JSON.stringify([location.origin, owner]);
}

const legacyDraftKey = 'cma:bot-father-draft:v1';
const draftKey = 'cma:bot-father-draft:v2';
const draftLifetime = 30 * 60 * 1000;

interface SetupHandoff {
  readonly owner: string | null;
  readonly draft: string;
  readonly expiresAt: number;
  readonly signOutNotice: string | null;
}

let lastOwner: string | undefined;
let generation = 0;
let revoked = false;

export function readBotRecovery(kind: RecordKind, owner: string) {
  return tabStorage().getItem(storageKey(kind, owner));
}

export function writeBotRecovery(kind: RecordKind, owner: string, value: string | undefined) {
  const key = storageKey(kind, owner);
  if (value === undefined) tabStorage().removeItem(key);
  else tabStorage().setItem(key, value);
}

function readHandoff(): SetupHandoff | undefined {
  if (revoked) return undefined;
  const stored = tabStorage().getItem(draftKey);
  if (stored === null || stored === '') return undefined;
  const value: unknown = JSON.parse(stored);
  const notice = browserStorage().getItem(SIGN_OUT_NOTICE_KEY);
  if (
    value &&
    typeof value === 'object' &&
    'owner' in value &&
    (value.owner === null || (typeof value.owner === 'string' && value.owner !== '')) &&
    'draft' in value &&
    typeof value.draft === 'string' &&
    'expiresAt' in value &&
    typeof value.expiresAt === 'number' &&
    Number.isSafeInteger(value.expiresAt) &&
    value.expiresAt > Date.now() &&
    'signOutNotice' in value &&
    value.signOutNotice === notice
  )
    return {
      owner: value.owner,
      draft: value.draft,
      expiresAt: value.expiresAt,
      signOutNotice: notice,
    };
}

export function botSetupGeneration() {
  return generation;
}

export function stageBotSetupDraft(draft: string, expectedGeneration: number) {
  if (generation !== expectedGeneration) return;
  const value: SetupHandoff = {
    owner: lastOwner ?? null,
    draft,
    expiresAt: Date.now() + draftLifetime,
    signOutNotice: browserStorage().getItem(SIGN_OUT_NOTICE_KEY),
  };
  tabStorage().setItem(draftKey, JSON.stringify(value));
  revoked = false;
}

export function clearBotSetupDraft() {
  revoked = true;
  try {
    tabStorage().removeItem(draftKey);
  } catch {
    // Replace a refused deletion with a durable invalidation when storage permits it.
    try {
      tabStorage().setItem(draftKey, '');
    } catch {
      console.warn('Could not invalidate saved Bot setup in tab storage.');
    }
  }
}

export function invalidateBotSetupDraft() {
  generation++;
  lastOwner = undefined;
  clearBotSetupDraft();
  removeLegacySetupDraft();
}

function removeLegacySetupDraft() {
  try {
    const storage = tabStorage();
    if (storage.getItem(legacyDraftKey) !== null) storage.removeItem(legacyDraftKey);
  } catch {
    console.warn('Could not remove an older Bot setup record.');
  }
}

/** Establish handoff ownership before mounting the authenticated surface. */
export function retainBotSetupOwner(owner: string) {
  const changed = lastOwner !== owner;
  let replaced = lastOwner !== undefined && changed;
  if (changed) generation++;
  lastOwner = owner;
  if (changed) removeLegacySetupDraft();
  try {
    const handoff = readHandoff();
    if (handoff?.owner && handoff.owner !== owner) replaced = true;
    if (replaced) clearBotSetupDraft();
    else if (handoff?.owner === null) {
      tabStorage().setItem(draftKey, JSON.stringify({ ...handoff, owner }));
    }
  } catch {
    clearBotSetupDraft();
  }
  return replaced;
}

export function readBotSetupDraft(owner: string) {
  const handoff = readHandoff();
  return handoff?.owner === owner ? handoff.draft : undefined;
}
