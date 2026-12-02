import {
  agentShareHandoffPrefix,
  browserStorage,
  sessionRecordsReadable,
  tabStorage,
} from './persisted';
import { SIGN_OUT_NOTICE_KEY } from './authRecovery';
import type { ResourceRevocationStatus, ResourceShare, ShareReceipt } from '@cma/client';
import { requireTaskStorage } from '../create/taskIdentity';
import type { ShareTarget } from '../resources/sharing';

export interface RetainedShareChange {
  readonly key: string;
  readonly shareId: string;
  readonly revision: number;
  readonly organization: string;
  readonly mode: ResourceShare['mode'];
  readonly revoked: boolean;
  readonly operation?: string;
}
const shareChangeKey = (owner: string, target: ShareTarget) =>
  `cma:resource-revocation:${JSON.stringify([owner, target.kind, target.id])}`;
const mode = (value: unknown) =>
  typeof value === 'string' && ['view', 'view_write', 'org_roles'].includes(value);

export function readShareChanges(
  owner: string,
  target: ShareTarget,
): readonly RetainedShareChange[] {
  requireTaskStorage();
  const raw = tabStorage().getItem(shareChangeKey(owner, target));
  if (raw === null) return [];
  const parsed: unknown = JSON.parse(raw);
  if (
    !Array.isArray(parsed) ||
    parsed.length > 64 ||
    parsed.some((item: unknown) => {
      if (typeof item !== 'object' || item === null) return true;
      const row = item as Record<string, unknown>;
      return (
        typeof row.key !== 'string' ||
        !/^[\x21-\x7e]{1,255}$/.test(row.key) ||
        typeof row.shareId !== 'string' ||
        row.shareId.length === 0 ||
        row.shareId.length > 128 ||
        typeof row.organization !== 'string' ||
        row.organization.length === 0 ||
        row.organization.length > 256 ||
        typeof row.revision !== 'number' ||
        !Number.isSafeInteger(row.revision) ||
        row.revision < 1 ||
        typeof row.revoked !== 'boolean' ||
        !mode(row.mode) ||
        (row.operation !== undefined &&
          (typeof row.operation !== 'string' || !/^[a-f0-9]{64}$/.test(row.operation)))
      );
    })
  )
    throw new Error(
      'Saved share changes could not be read. Restore session storage before retrying.',
    );
  const rows = parsed as RetainedShareChange[];
  if (
    new Set(rows.map((row) => row.shareId)).size !== rows.length ||
    new Set(rows.map((row) => row.key)).size !== rows.length
  )
    throw new Error('Saved share changes contain conflicting requests.');
  return rows;
}
export function saveShareChange(owner: string, target: ShareTarget, change: RetainedShareChange) {
  const rows = readShareChanges(owner, target);
  const prior = rows.find((row) => row.shareId === change.shareId);
  if (
    prior &&
    (prior.key !== change.key ||
      prior.revision !== change.revision ||
      prior.organization !== change.organization ||
      prior.mode !== change.mode ||
      prior.revoked !== change.revoked ||
      (prior.operation !== undefined && prior.operation !== change.operation))
  )
    throw new Error('Confirm the saved share change before starting another one.');
  const next = [...rows.filter((row) => row.shareId !== change.shareId), change];
  if (next.length > 64) throw new Error('Too many share changes are waiting for confirmation.');
  tabStorage().setItem(shareChangeKey(owner, target), JSON.stringify(next));
}
export function forgetShareChange(owner: string, target: ShareTarget, change: RetainedShareChange) {
  const rows = readShareChanges(owner, target);
  const prior = rows.find((row) => row.shareId === change.shareId);
  if (prior && prior.key !== change.key)
    throw new Error('The saved share request changed. Check it before continuing.');
  const next = rows.filter((row) => row.shareId !== change.shareId);
  if (next.length) tabStorage().setItem(shareChangeKey(owner, target), JSON.stringify(next));
  else tabStorage().removeItem(shareChangeKey(owner, target));
}
export function matchesShareChange(
  receipt: ShareReceipt,
  target: { readonly kind: 'agent' | 'sandbox'; readonly id: string },
  change: Pick<RetainedShareChange, 'shareId' | 'revision' | 'mode' | 'revoked' | 'organization'>,
): boolean {
  const share = receipt.share;
  return (
    share.selector.kind === target.kind &&
    ('agent_id' in share.selector ? share.selector.agent_id : share.selector.sandbox_id) ===
      target.id &&
    share.id === change.shareId &&
    share.revision === change.revision + 1 &&
    share.target_org_id === change.organization &&
    share.mode === change.mode &&
    (share.revoked_at !== null) === change.revoked
  );
}

export interface RevocationScope {
  readonly owner: string;
  readonly kind: 'agent' | 'sandbox';
  readonly id: string;
}

export interface RevocationEvidence {
  readonly operation: string;
  readonly shareId: string;
  readonly revision: number;
  readonly organization: string;
  readonly mode: ResourceShare['mode'];
  readonly revoked: boolean;
}

const changed = 'cma:revocation-evidence-changed';
const limit = 64 * 1024;
const boundedText = (value: unknown, length: number) =>
  typeof value === 'string' && value.length > 0 && value.length <= length;

export function assertRevocationScope(scope: RevocationScope) {
  requireTaskStorage();
  const viewer = tabStorage().getItem('cma:task-viewer');
  if (
    !boundedText(scope.owner, 1024) ||
    !boundedText(scope.id, 1024) ||
    !['agent', 'sandbox'].includes(scope.kind) ||
    (viewer !== null && viewer !== scope.owner)
  )
    throw new Error('Saved external request status is unavailable for this account.');
}

function revocationEvidenceKey(scope: RevocationScope) {
  assertRevocationScope(scope);
  return `cma:resource-revocation:observed:${JSON.stringify([scope.owner, scope.kind, scope.id])}`;
}

function valid(row: unknown): row is RevocationEvidence {
  if (typeof row !== 'object' || row === null) return false;
  const value = row as Record<string, unknown>;
  return (
    typeof value.operation === 'string' &&
    /^[a-f0-9]{64}$/.test(value.operation) &&
    boundedText(value.shareId, 128) &&
    typeof value.revision === 'number' &&
    Number.isSafeInteger(value.revision) &&
    value.revision >= 1 &&
    boundedText(value.organization, 256) &&
    typeof value.mode === 'string' &&
    ['view', 'view_write', 'org_roles'].includes(value.mode) &&
    typeof value.revoked === 'boolean'
  );
}

export function readRevocationEvidence(scope: RevocationScope): readonly RevocationEvidence[] {
  const raw = tabStorage().getItem(revocationEvidenceKey(scope));
  if (raw === null) return [];
  if (raw.length > limit || new TextEncoder().encode(raw).length > limit)
    throw new Error('Saved external request status is too large.');
  const parsed: unknown = JSON.parse(raw);
  if (typeof parsed !== 'object' || parsed === null)
    throw new Error('Saved external request status could not be read.');
  const value = parsed as Record<string, unknown>;
  if (
    value.version !== 1 ||
    !Array.isArray(value.records) ||
    value.records.length > 64 ||
    !value.records.every(valid) ||
    new Set(value.records.map((row) => row.operation)).size !== value.records.length
  )
    throw new Error('Saved external request status could not be read.');
  return value.records;
}

function write(scope: RevocationScope, records: readonly RevocationEvidence[]) {
  const key = revocationEvidenceKey(scope);
  if (records.length === 0) tabStorage().removeItem(key);
  else {
    const raw = JSON.stringify({ version: 1, records });
    if (records.length > 64 || new TextEncoder().encode(raw).length > limit)
      throw new Error('Too many external requests are waiting for confirmation.');
    tabStorage().setItem(key, raw);
  }
  window.dispatchEvent(new Event(changed));
}

export function matchesRevocationEvidence(
  scope: RevocationScope,
  evidence: RevocationEvidence,
  status: ResourceRevocationStatus,
) {
  return (
    status.operation_id === evidence.operation &&
    status.share_id === evidence.shareId &&
    status.expected_revision === evidence.revision &&
    status.state === 'effective' &&
    status.receipt !== null &&
    status.receipt.operation_id === evidence.operation &&
    Number.isSafeInteger(status.unresolved_effects) &&
    status.unresolved_effects >= 0 &&
    status.unresolved_effects <= 8192 &&
    matchesShareChange(status.receipt, scope, evidence)
  );
}

export function retainRevocationEvidence(scope: RevocationScope, status: ResourceRevocationStatus) {
  const receipt = status.receipt;
  if (!receipt || status.state !== 'effective') throw new Error('Access change is not confirmed.');
  const evidence: RevocationEvidence = {
    operation: status.operation_id,
    shareId: status.share_id,
    revision: status.expected_revision,
    organization: receipt.share.target_org_id,
    mode: receipt.share.mode,
    revoked: receipt.share.revoked_at !== null,
  };
  if (!valid(evidence) || !matchesRevocationEvidence(scope, evidence, status))
    throw new Error('External request status does not match the access change.');
  const records = readRevocationEvidence(scope);
  const prior = records.find((row) => row.operation === evidence.operation);
  if (prior && !matchesRevocationEvidence(scope, prior, status))
    throw new Error('The original access change receipt changed.');
  if (status.unresolved_effects === 0) {
    if (prior)
      write(
        scope,
        records.filter((row) => row.operation !== evidence.operation),
      );
  } else if (!prior) write(scope, [...records, evidence]);
}

export function subscribeRevocationEvidence(listener: () => void) {
  window.addEventListener(changed, listener);
  window.addEventListener('storage', listener);
  return () => {
    window.removeEventListener(changed, listener);
    window.removeEventListener('storage', listener);
  };
}

export interface RevocationIntent {
  readonly key: string;
  readonly shareId: string;
  readonly revision: number;
  readonly operation?: string;
}

const revocationPrefix = 'cma:resource-revocation:';
const revocationIntentKey = (owner: string, agent: string) =>
  `${revocationPrefix}${JSON.stringify([owner, agent])}`;

export function readRevocations(owner: string, agent: string): readonly RevocationIntent[] {
  requireTaskStorage();
  const raw = tabStorage().getItem(revocationIntentKey(owner, agent));
  if (raw === null) return [];
  const value: unknown = JSON.parse(raw);
  if (
    !Array.isArray(value) ||
    value.length > 64 ||
    value.some((item: unknown) => {
      if (typeof item !== 'object' || item === null) return true;
      const row = item as Record<string, unknown>;
      return (
        typeof row.key !== 'string' ||
        !/^[\x21-\x7e]{1,255}$/.test(row.key) ||
        typeof row.shareId !== 'string' ||
        row.shareId.length === 0 ||
        row.shareId.length > 128 ||
        typeof row.revision !== 'number' ||
        !Number.isSafeInteger(row.revision) ||
        row.revision < 1 ||
        (row.operation !== undefined &&
          (typeof row.operation !== 'string' || !/^[a-f0-9]{64}$/.test(row.operation)))
      );
    })
  )
    throw new Error('Saved revocation could not be read. Restore session storage before retrying.');
  const rows = value as RevocationIntent[];
  if (new Set(rows.map((row) => row.shareId)).size !== rows.length)
    throw new Error('Saved revocation contains conflicting requests.');
  return rows;
}

export function saveRevocation(owner: string, agent: string, intent: RevocationIntent) {
  const previous = readRevocations(owner, agent);
  const rows = [...previous.filter((row) => row.shareId !== intent.shareId), intent];
  if (rows.length > 64) throw new Error('Too many share changes are waiting for confirmation.');
  tabStorage().setItem(revocationIntentKey(owner, agent), JSON.stringify(rows));
}

export function forgetRevocation(owner: string, agent: string, share: string) {
  const rows = readRevocations(owner, agent).filter((row) => row.shareId !== share);
  if (rows.length === 0) tabStorage().removeItem(revocationIntentKey(owner, agent));
  else tabStorage().setItem(revocationIntentKey(owner, agent), JSON.stringify(rows));
}

const shareHandoffLifetime = 30 * 60 * 1000;
const revokedHandoffs = new Set<string>();

interface AgentShareHandoff {
  readonly token: string;
  readonly expiresAt: number;
  readonly owner: string | null;
  readonly signOutNotice: string | null;
}

export function isAgentShareToken(value: string): boolean {
  return /^[a-f0-9]{64}$/.test(value);
}

function shareHandoff(id: string, owner?: string): AgentShareHandoff | undefined {
  if (!sessionRecordsReadable() || revokedHandoffs.has(id)) return undefined;
  try {
    const stored: unknown = JSON.parse(
      tabStorage().getItem(agentShareHandoffPrefix + id) ?? 'null',
    );
    const notice = browserStorage().getItem(SIGN_OUT_NOTICE_KEY);
    if (
      stored &&
      typeof stored === 'object' &&
      'token' in stored &&
      typeof stored.token === 'string' &&
      isAgentShareToken(stored.token) &&
      'expiresAt' in stored &&
      typeof stored.expiresAt === 'number' &&
      Number.isFinite(stored.expiresAt) &&
      stored.expiresAt > Date.now() &&
      'owner' in stored &&
      (stored.owner === null || (typeof stored.owner === 'string' && stored.owner === owner)) &&
      'signOutNotice' in stored &&
      stored.signOutNotice === notice
    )
      return {
        token: stored.token,
        expiresAt: stored.expiresAt,
        owner: stored.owner,
        signOutNotice: notice,
      };
  } catch {
    // An unreadable or legacy record cannot establish the handoff's authority.
  }
  return undefined;
}

export function readAgentShareHandoff(id: string, owner?: string): string | undefined {
  return shareHandoff(id, owner)?.token;
}

/** Bind an anonymous OAuth handoff before using it in an authenticated request. */
export function claimAgentShareHandoff(id: string, owner: string): string | undefined {
  const stored = shareHandoff(id, owner);
  if (!stored) return undefined;
  if (stored.owner === null) {
    try {
      tabStorage().setItem(agentShareHandoffPrefix + id, JSON.stringify({ ...stored, owner }));
    } catch {
      return undefined;
    }
  }
  return stored.token;
}

export function writeAgentShareHandoff(id: string, token: string, owner?: string) {
  if (!isAgentShareToken(token) || !sessionRecordsReadable())
    throw new Error('Invalid share handoff.');
  const stored: AgentShareHandoff = {
    token,
    expiresAt: Date.now() + shareHandoffLifetime,
    owner: owner ?? null,
    signOutNotice: browserStorage().getItem(SIGN_OUT_NOTICE_KEY),
  };
  tabStorage().setItem(agentShareHandoffPrefix + id, JSON.stringify(stored));
  revokedHandoffs.delete(id);
}

export function clearAgentShareHandoff(id: string) {
  try {
    tabStorage().removeItem(agentShareHandoffPrefix + id);
    revokedHandoffs.delete(id);
  } catch {
    revokedHandoffs.add(id);
  }
}
