import type { UsageMetricRow } from '@cma/client';

const UNNAMED_SANDBOX = 'Unnamed Sandbox';

export function sandboxRowBaseName(name: string | null | undefined): string {
  const trimmed = name?.trim();
  return trimmed ? trimmed : UNNAMED_SANDBOX;
}

function stripSandboxPrefix(id: string): string {
  const match = /^[a-z]+[_-](.+)$/i.exec(id);
  return match?.[1] ?? id;
}

function cleanSlice(slice: string): string {
  return slice.replace(/^[-_]+|[-_]+$/g, '') || slice;
}

function singleShortSandboxId(id: string): string {
  if (id.length <= 12) return id;
  const token = stripSandboxPrefix(id);
  if (token.length <= 12) return cleanSlice(token);
  return cleanSlice(token.slice(-8));
}

export function shortSandboxIds(ids: readonly string[]): ReadonlyMap<string, string> {
  const uniqueIds = [...new Set(ids)];
  if (uniqueIds.length === 0) return new Map();
  if (uniqueIds.length === 1) {
    const id = uniqueIds[0]!;
    return new Map([[id, singleShortSandboxId(id)]]);
  }
  const tokens = uniqueIds.map((id) => ({
    id,
    token: id.length <= 12 ? id : stripSandboxPrefix(id),
  }));

  for (const length of [8, 12]) {
    const candidates = new Map<string, string>();
    for (const { id, token } of tokens) {
      const slice = token.length <= 12 ? token : token.slice(-length);
      candidates.set(id, cleanSlice(slice));
    }
    if (new Set(candidates.values()).size === uniqueIds.length) return candidates;
  }

  for (const length of [8, 12]) {
    const candidates = new Map<string, string>();
    for (const { id, token } of tokens) {
      const slice = token.length <= 12 ? token : token.slice(0, length);
      candidates.set(id, cleanSlice(slice));
    }
    if (new Set(candidates.values()).size === uniqueIds.length) return candidates;
  }

  // Order-independent fallback that remains unique across sorting, filtering, and refresh.
  return new Map(uniqueIds.map((id) => [id, id]));
}

export function sandboxRowDisambiguators(
  rows: readonly Pick<UsageMetricRow, 'sandbox_id' | 'name'>[],
): ReadonlyMap<string, string> {
  const groups = new Map<string, Pick<UsageMetricRow, 'sandbox_id' | 'name'>[]>();
  for (const row of rows) {
    const key = sandboxRowBaseName(row.name).toLowerCase();
    const group = groups.get(key) ?? [];
    group.push(row);
    groups.set(key, group);
  }
  const result = new Map<string, string>();
  for (const group of groups.values()) {
    const needsDisambiguation = group.length >= 2 || group.some((row) => !row.name.trim());
    if (!needsDisambiguation) continue;
    const ids = shortSandboxIds(group.map((row) => row.sandbox_id));
    for (const row of group) {
      const shortId = ids.get(row.sandbox_id);
      if (shortId) result.set(row.sandbox_id, shortId);
    }
  }
  // Guard against a literal row name colliding with another row's disambiguated identity.
  const identityBuckets = new Map<string, Pick<UsageMetricRow, 'sandbox_id' | 'name'>[]>();
  for (const row of rows) {
    const identity = sandboxRowIdentity(row, result.get(row.sandbox_id)).toLowerCase();
    const bucket = identityBuckets.get(identity) ?? [];
    bucket.push(row);
    identityBuckets.set(identity, bucket);
  }
  for (const bucket of identityBuckets.values()) {
    if (bucket.length < 2) continue;
    for (const row of bucket) result.set(row.sandbox_id, row.sandbox_id);
  }
  return result;
}

export function sandboxRowIdentity(
  row: Pick<UsageMetricRow, 'sandbox_id' | 'name'>,
  disambiguator?: string,
): string {
  const base = sandboxRowBaseName(row.name);
  if (disambiguator) return `${base} (${disambiguator})`;
  if (!row.name.trim()) return `${base} (${singleShortSandboxId(row.sandbox_id)})`;
  return base;
}
