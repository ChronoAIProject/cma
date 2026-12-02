const maxScopeLength = 2048;
const maxDraftBytes = 1024 * 1024;
const maxSnapshotBytes = 4 * maxDraftBytes;
const maxDrafts = 128;
const encoder = new TextEncoder();

export interface DraftSnapshot {
  readonly byScope: Readonly<Record<string, string>>;
}

export function validDraftScope(scope: string) {
  return (
    scope.trim().length > 0 &&
    scope.length <= maxScopeLength &&
    !Object.hasOwn(Object.prototype, scope)
  );
}

function validDraft(scope: string, raw: string) {
  if (!validDraftScope(scope) || encoder.encode(raw).length > maxDraftBytes) return false;
  if (!scope.startsWith('form:')) return true;
  if (!scope.slice('form:'.length).trim()) return false;
  const value: unknown = JSON.parse(raw);
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

function validate(entries: readonly [string, unknown][]): entries is readonly [string, string][] {
  return (
    entries.length <= maxDrafts &&
    entries.every(([scope, raw]) => typeof raw === 'string' && validDraft(scope, raw)) &&
    encoder.encode(JSON.stringify(entries)).length <= maxSnapshotBytes
  );
}

export function decodeDraftSnapshot(stored: unknown): DraftSnapshot {
  if (stored === null || typeof stored !== 'object' || !('byScope' in stored))
    throw new Error('Invalid saved drafts.');
  const { byScope } = stored;
  if (byScope === null || typeof byScope !== 'object' || Array.isArray(byScope))
    throw new Error('Invalid saved draft scopes.');
  const entries = Object.entries(byScope);
  if (!validate(entries)) throw new Error('Invalid saved draft entry.');
  return { byScope: Object.fromEntries(entries) };
}

export function fitsDraftSnapshot(byScope: DraftSnapshot['byScope']) {
  try {
    return validate(Object.entries(byScope));
  } catch {
    return false;
  }
}
