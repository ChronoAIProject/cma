import { createHash } from 'node:crypto';
import { readFileSync, readdirSync } from 'node:fs';
import type { Plugin, ResolvedConfig } from 'vite';
import type { BuildSwitch, SwitchInput, WebSwitchManifest } from '../src/shell/switchManifest';
import type { BuildIdentity } from './identity';

const moduleName = 'virtual:web-switch-manifest';
const resolvedModule = '\0' + moduleName;
const catalog = new URL('../../config/switch-registry/', import.meta.url);

function object(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function readJson(file: URL): unknown {
  try {
    return JSON.parse(readFileSync(file, 'utf8'));
  } catch {
    // Keep raw file contents out of Vite diagnostics.
    throw new Error('Unable to read the Web switch catalog input');
  }
}

export function readWebSwitchCatalog(directory = catalog) {
  const index = readJson(new URL('index.json', directory));
  if (
    !object(index) ||
    index.schema_version !== 1 ||
    typeof index.registry_version !== 'number' ||
    !Number.isSafeInteger(index.registry_version) ||
    index.registry_version < 1 ||
    index.entries !== 'entries'
  ) {
    throw new Error('Unsupported switch catalog index for the Web build');
  }

  const entries = new Map<string, { id: string; key: string; default: boolean }>();
  const shards = new URL('entries/', directory);
  for (const name of readdirSync(shards).sort()) {
    if (!/^[a-z0-9-]+\.json$/.test(name)) throw new Error('Invalid switch catalog shard name');
    const shard = readJson(new URL(name, shards));
    if (!object(shard) || !Array.isArray(shard.entries)) {
      throw new Error('Invalid switch catalog shard');
    }
    const rows: unknown[] = shard.entries;
    for (const row of rows) {
      if (!object(row) || typeof row.key !== 'string')
        throw new Error('Invalid switch catalog entry');
      if (!/^VITE_[A-Z0-9_]+$/.test(row.key) || row.status !== 'active') continue;
      const key = row.key;
      if (
        row.service !== 'web' ||
        row.lifecycle !== 'build' ||
        row.id !== `web:${key}` ||
        row.kind !== 'bool' ||
        row.exposure !== 'safe' ||
        !object(row.default) ||
        typeof row.default.literal !== 'boolean'
      ) {
        throw new Error(`Unsupported manifest contract for ${key}`);
      }
      if (entries.has(key)) throw new Error(`Duplicate Web switch ${key}`);
      entries.set(key, { id: row.id, key, default: row.default.literal });
    }
  }
  if (!entries.size) throw new Error('The catalog has no active Web switches');
  return {
    version: index.registry_version,
    entries: [...entries.values()].sort((a, b) => (a.key < b.key ? -1 : 1)),
  };
}

function resolvedInput(raw: unknown, fromProcess: boolean): SwitchInput {
  if (raw === undefined) return { source: 'default', input: null };
  return {
    source: fromProcess ? 'process' : 'env-file',
    input: raw === 'true' ? true : raw === 'false' ? false : 'invalid',
  };
}

export function webSwitchManifest(
  identity: BuildIdentity,
  config: Pick<ResolvedConfig, 'env' | 'define'>,
  processEnv: Readonly<NodeJS.ProcessEnv>,
  registry = readWebSwitchCatalog(),
): WebSwitchManifest {
  const switches = registry.entries.map((entry): BuildSwitch => {
    const { key } = entry;
    if (Object.hasOwn(config.define ?? {}, `import.meta.env.${key}`)) {
      throw new Error(`Define override prevents Vite switch readback for ${key}`);
    }
    const value = resolvedInput(config.env[key], Object.hasOwn(processEnv, key));
    return {
      ...entry,
      ...value,
      // Existing Web readers enable only the exact string "true".
      effective: value.source === 'default' ? entry.default : value.input === true,
    };
  });
  const manifest = {
    schemaVersion: 1,
    registryVersion: registry.version,
    build: identity,
    promotionScope: identity.local ? 'local' : 'unverified',
    switches,
  } satisfies Omit<WebSwitchManifest, 'digest'>;
  const digest = createHash('sha256').update(JSON.stringify(manifest)).digest('hex');
  return { ...manifest, digest };
}

export function webSwitchManifestPlugin(identity: BuildIdentity): Plugin {
  let evidence: string;
  return {
    name: 'cma-web-switch-manifest',
    configResolved(config) {
      evidence = JSON.stringify(webSwitchManifest(identity, config, process.env));
    },
    resolveId(id) {
      return id === moduleName ? resolvedModule : null;
    },
    load(id) {
      return id === resolvedModule ? `export const manifest = ${evidence};` : null;
    },
    generateBundle() {
      this.emitFile({ type: 'asset', fileName: 'switch-manifest.json', source: evidence });
    },
  };
}
