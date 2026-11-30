import type { WarmPoolView } from '@cma/client';

export interface WarmPoolImageParts {
  readonly repository: string;
  readonly versionLabel: string;
  readonly visibleLabel: string;
  readonly accessibleLabel: string;
}

export function warmPoolImageParts(image: string, version?: string): WarmPoolImageParts {
  const [reference = '', digest] = image.split('@');
  const name = reference.slice(reference.lastIndexOf('/') + 1);
  const tagSeparator = name.indexOf(':');
  const repository = tagSeparator < 0 ? name : name.slice(0, tagSeparator);
  const tag = tagSeparator < 0 ? undefined : name.slice(tagSeparator + 1);
  const digestLabel = digest?.slice(0, 'sha256:'.length + 12);
  const versionLabel = version ?? tag ?? digestLabel ?? 'Version unavailable';
  return {
    repository,
    versionLabel,
    visibleLabel: `${repository} · ${versionLabel}`,
    accessibleLabel: repository ? `${repository} ${versionLabel}` : versionLabel,
  };
}

export function warmPoolFamily(pool: Pick<WarmPoolView, 'machine'>): string {
  return pool.machine ? 'Shared desktop' : 'Standard';
}

export function warmPoolSizeLabel(pool: Pick<WarmPoolView, 'cpu_millis' | 'memory_mib'>): string {
  return `${String(pool.cpu_millis)} millicores / ${String(pool.memory_mib)} MiB`;
}

export function warmPoolIdentity(
  pool: Pick<WarmPoolView, 'machine' | 'image' | 'cpu_millis' | 'memory_mib'>,
  runtimeVersion?: string,
  disambiguator?: string,
): string {
  const image = warmPoolImageParts(pool.image, runtimeVersion).accessibleLabel;
  const parts = [warmPoolFamily(pool), image, warmPoolSizeLabel(pool)];
  if (disambiguator) parts.push(`pool ${disambiguator}`);
  return parts.join(', ');
}

export function warmPoolImageContext(
  pool: Pick<WarmPoolView, 'machine' | 'cpu_millis' | 'memory_mib'>,
  disambiguator?: string,
): string {
  const parts = [warmPoolFamily(pool), warmPoolSizeLabel(pool)];
  if (disambiguator) parts.push(`pool ${disambiguator}`);
  return parts.join(', ');
}

function stripPoolPrefix(id: string): string {
  const match = /^[a-z]+_(.+)$/i.exec(id);
  return match?.[1] ?? id;
}

function cleanSlice(slice: string): string {
  return slice.replace(/^[-_]+/, '') || slice;
}

function shortPoolIds(ids: readonly string[]): ReadonlyMap<string, string> {
  const uniqueIds = [...new Set(ids)];
  const tokens = uniqueIds.map((id) => ({ id, token: stripPoolPrefix(id) }));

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

  const fallback = new Map<string, string>();
  const used = new Set<string>();
  for (const { id, token } of tokens) {
    const base = cleanSlice(token.length <= 12 ? token : `${token.slice(0, 4)}…${token.slice(-4)}`);
    let candidate = base;
    let suffix = 2;
    while (used.has(candidate)) {
      candidate = `${base}-${String(suffix)}`;
      suffix += 1;
    }
    used.add(candidate);
    fallback.set(id, candidate);
  }
  return fallback;
}

export function warmPoolDisambiguators(
  pools: readonly WarmPoolView[],
  versionFor: (image: string) => string | undefined,
): ReadonlyMap<string, string> {
  const groups = new Map<string, WarmPoolView[]>();
  for (const pool of pools) {
    const key = warmPoolIdentity(pool, versionFor(pool.image)).toLowerCase();
    const group = groups.get(key) ?? [];
    group.push(pool);
    groups.set(key, group);
  }
  const result = new Map<string, string>();
  for (const group of groups.values()) {
    if (group.length < 2) continue;
    const ids = shortPoolIds(group.map((pool) => pool.id));
    for (const pool of group) {
      const shortId = ids.get(pool.id);
      if (shortId) result.set(pool.id, shortId);
    }
  }
  return result;
}
