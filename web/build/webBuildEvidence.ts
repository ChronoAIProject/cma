import type { Plugin } from 'vite';
import registry from '../../config/switch-registry/index.json';
import webRegistry from '../../config/switch-registry/entries/web.json';
import type { WebBuildManifest } from '../src/operator/WebBuildEvidence';
import type { BuildIdentity } from './identity';

type BuildInputs = Readonly<Record<string, string | undefined>>;

export function compileWebBuildManifest(
  identity: BuildIdentity,
  viteInputs: BuildInputs,
  recoveryInputs: BuildInputs,
): WebBuildManifest {
  const settings = webRegistry.entries
    .filter(
      (entry) =>
        entry.service === 'web' &&
        entry.lifecycle === 'build' &&
        entry.status === 'active' &&
        entry.exposure === 'safe',
    )
    .map((entry) => {
      if (entry.kind !== 'bool' || entry.default.literal !== false)
        throw new Error(`No Web evidence resolver for ${entry.key}`);
      const inputs = entry.key.startsWith('VITE_') ? viteInputs : recoveryInputs;
      if (inputs === recoveryInputs && !Object.hasOwn(inputs, entry.key))
        throw new Error(`No Web evidence input for ${entry.key}`);
      const input = inputs[entry.key];
      return {
        key: entry.key,
        defaultValue: entry.default.literal,
        value: input === 'true',
        source: input === undefined ? ('default' as const) : ('build-input' as const),
      };
    });
  return {
    identity,
    registryVersion: registry.registry_version,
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
      if (id === resolvedId)
        return `export default ${JSON.stringify(compileWebBuildManifest(identity, inputs, recoveryInputs))}`;
    },
  };
}
