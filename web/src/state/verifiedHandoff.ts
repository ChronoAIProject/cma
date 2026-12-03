import { SIGN_OUT_NOTICE_KEY } from './authRecovery';
import {
  agentShareHandoffPrefix,
  botSetupHandoffKey,
  browserStorage,
  documentShareHandoffPrefix,
  legacyBotSetupHandoffKey,
  ownedTabStorage,
  removeVerifiedHandoffRecord,
} from './persisted';

const lifetime = 30 * 60 * 1000;
let verifiedOwner: string | undefined;
let lastVerifiedOwner: string | undefined;
let generation = 0;
const revokedKeys = new Set<string>();

type PayloadField = 'token' | 'agentToken' | 'draft';

interface Handoff {
  readonly owner: string | null;
  readonly expiresAt: number;
  readonly signOutNotice: string | null;
  readonly payload: string;
}

export function validShareToken(value: string | null): value is string {
  return value !== null && /^[a-f0-9]{64}$/.test(value);
}

function payloadField(key: string): PayloadField | undefined {
  if (key === botSetupHandoffKey) return 'draft';
  if (key.startsWith(documentShareHandoffPrefix)) return 'token';
  // Earlier clients could read the old token field without verifying its owner.
  if (key.startsWith(agentShareHandoffPrefix)) return 'agentToken';
}

function signOutNotice() {
  return browserStorage().getItem(SIGN_OUT_NOTICE_KEY);
}

function decode(
  raw: string | null,
  field: PayloadField,
  notice: string | null,
): Handoff | undefined {
  if (!raw) return undefined;
  const record: unknown = JSON.parse(raw);
  if (!record || typeof record !== 'object') return undefined;
  const {
    owner,
    expiresAt,
    signOutNotice: savedNotice,
    [field]: payload,
  } = record as Record<string, unknown>;
  if (
    typeof payload === 'string' &&
    (field === 'draft' ? payload !== '' : validShareToken(payload)) &&
    (owner === null || (typeof owner === 'string' && owner !== '')) &&
    typeof expiresAt === 'number' &&
    Number.isSafeInteger(expiresAt) &&
    expiresAt > Date.now() &&
    savedNotice === notice
  ) {
    return { owner, expiresAt, signOutNotice: notice, payload };
  }
}

function write(storage: Storage, key: string, field: PayloadField, handoff: Handoff) {
  const { payload, ...authority } = handoff;
  storage.setItem(key, JSON.stringify({ ...authority, [field]: payload }));
  revokedKeys.delete(key);
}

function revoke(storage: Storage, key: string) {
  revokedKeys.add(key);
  try {
    removeVerifiedHandoffRecord(storage, key);
    revokedKeys.delete(key);
  } catch {
    console.warn('Could not invalidate a saved sign-in handoff.');
  }
}

/** Claim pending records before rendering any authenticated readers. */
export function retainVerifiedHandoffOwner(owner: string): boolean {
  if (verifiedOwner === owner) return false;
  const canClaimPending = verifiedOwner === undefined;
  let replaced = lastVerifiedOwner !== undefined && lastVerifiedOwner !== owner;
  verifiedOwner = owner;
  lastVerifiedOwner = owner;
  generation++;
  try {
    const storage = ownedTabStorage();
    const notice = signOutNotice();
    const keys = Array.from({ length: storage.length }, (_, index) => storage.key(index));
    for (const key of keys) {
      if (key === null) continue;
      if (key === legacyBotSetupHandoffKey) {
        revoke(storage, key);
        continue;
      }
      const field = payloadField(key);
      if (field === undefined) continue;
      try {
        const handoff = decode(storage.getItem(key), field, notice);
        if (field === 'draft' && handoff?.owner && handoff.owner !== owner) replaced = true;
        if (
          revokedKeys.has(key) ||
          !handoff ||
          (handoff.owner !== owner && !(handoff.owner === null && canClaimPending))
        ) {
          revoke(storage, key);
        } else if (handoff.owner === null) {
          write(storage, key, field, { ...handoff, owner });
        }
      } catch {
        revoke(storage, key);
        console.warn('Could not verify a saved sign-in handoff.');
      }
    }
  } catch {
    console.warn('Could not verify saved sign-in handoffs.');
  }
  return replaced;
}

export function suspendVerifiedHandoffOwner() {
  if (verifiedOwner === undefined) return;
  verifiedOwner = undefined;
  generation++;
}

export function resetVerifiedHandoffOwner() {
  verifiedOwner = undefined;
  lastVerifiedOwner = undefined;
  generation++;
}

export function handoffGeneration() {
  return generation;
}

export function isVerifiedHandoffOwner(owner: string): boolean {
  return verifiedOwner === owner;
}

export function stageVerifiedHandoff(key: string, payload: string, expectedGeneration: number) {
  if (expectedGeneration !== generation) return;
  const field = payloadField(key);
  if (field === undefined) throw new Error('Unknown sign-in handoff.');
  write(ownedTabStorage(), key, field, {
    payload,
    // A setup URL can survive a lapse. Keep its last owner until confirmed sign-out.
    owner: (field === 'draft' ? lastVerifiedOwner : verifiedOwner) ?? null,
    expiresAt: Date.now() + lifetime,
    signOutNotice: signOutNotice(),
  });
}

function readHandoff(key: string) {
  if (revokedKeys.has(key)) return undefined;
  const field = payloadField(key);
  if (field === undefined) return undefined;
  return decode(ownedTabStorage().getItem(key), field, signOutNotice());
}

export function readVerifiedHandoff(key: string, owner: string): string | undefined {
  if (!isVerifiedHandoffOwner(owner)) return undefined;
  const handoff = readHandoff(key);
  return handoff?.owner === owner ? handoff.payload : undefined;
}

export function hasPendingVerifiedHandoff(key: string): boolean {
  return verifiedOwner === undefined && readHandoff(key)?.owner === null;
}

export function clearVerifiedHandoff(key: string, expectedGeneration: number) {
  if (expectedGeneration !== generation) return;
  revoke(ownedTabStorage(), key);
}
