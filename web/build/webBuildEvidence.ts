import { existsSync, readFileSync } from 'node:fs';
import type { Plugin } from 'vite';
import type { WebBuildManifest } from '../src/operator/WebBuildEvidence';
import type { BuildIdentity } from './identity';

type BuildInputs = Readonly<Record<string, string | undefined>>;

const registryIndex = new URL('../../config/switch-registry/index.json', import.meta.url);
const webRegistry = new URL('../../config/switch-registry/entries/web.json', import.meta.url);

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function readWebRegistry() {
  const index: unknown = JSON.parse(readFileSync(registryIndex, 'utf8'));
  const catalog: unknown = JSON.parse(readFileSync(webRegistry, 'utf8'));
  if (
    !isRecord(index) ||
    typeof index.registry_version !== 'number' ||
    !Number.isSafeInteger(index.registry_version) ||
    index.registry_version < 1 ||
    !isRecord(catalog) ||
    !Array.isArray(catalog.entries)
  ) {
    throw new Error('Invalid Web switch registry');
  }
  const entries: readonly unknown[] = catalog.entries;
  return { version: index.registry_version, entries };
}

export function compileWebBuildManifest(
  identity: BuildIdentity,
  viteInputs: BuildInputs,
  recoveryInputs: BuildInputs,
): WebBuildManifest {
  const registry = readWebRegistry();
  const settings = registry.entries
    .map((entry) => {
      if (!isRecord(entry)) throw new Error('Invalid Web switch registry entry');
      return entry;
    })
    .filter(
      (entry) =>
        entry.service === 'web' &&
        entry.lifecycle === 'build' &&
        entry.status === 'active' &&
        entry.exposure === 'safe',
    )
    .map((entry) => {
      const { key, kind, default: registeredDefault } = entry;
      if (typeof key !== 'string' || !/^[A-Z][A-Z0-9_]*$/.test(key))
        throw new Error('Invalid Web switch registry key');
      if (kind !== 'bool' || !isRecord(registeredDefault) || registeredDefault.literal !== false)
        throw new Error(`No Web evidence resolver for ${key}`);
      const inputs = key.startsWith('VITE_') ? viteInputs : recoveryInputs;
      if (inputs === recoveryInputs && !Object.hasOwn(inputs, key))
        throw new Error(`No Web evidence input for ${key}`);
      const input = inputs[key];
      return {
        key,
        defaultValue: registeredDefault.literal,
        value: input === 'true',
        source: input === undefined ? ('default' as const) : ('build-input' as const),
      };
    });
  return {
    identity,
    registryVersion: registry.version,
    promotionEligible: !identity.local,
    settings,
  };
}

export function webBuildEvidence(identity: BuildIdentity, recoveryInputs: BuildInputs): Plugin {
  const moduleId = 'virtual:cma-web-build-evidence';
  const resolvedId = '\0' + moduleId;
  let inputs: BuildInputs = {};
  return {
    name: 'cma-web-build-evidence',
    configResolved(config) {
      // Use Vite's final environment so the manifest follows the consumer's precedence.
      inputs = config.env;
    },
    resolveId(id) {
      if (id === moduleId) return resolvedId;
    },
    load(id) {
      if (id !== resolvedId) return;
      // The packaging benchmark can build current Web sources using a recipe
      // that predates the registry inputs. Such a build cannot enable the view.
      if (inputs.VITE_WEB_BUILD_CONFIGURATION_ENABLED !== 'true' && !existsSync(registryIndex))
        return 'export default null';
      return `export default ${JSON.stringify(compileWebBuildManifest(identity, inputs, recoveryInputs))}`;
    },
  };
}
