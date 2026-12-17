import { fileURLToPath } from 'node:url';
import { readFileSync } from 'node:fs';
import { capabilityAnchor, capabilityResolver, sourcePath } from '../migration-capabilities.mjs';
import {
  capabilitySitePaths,
  readCapabilitySites,
  siteKey,
} from '../migration-capability-sites.mjs';

const root = fileURLToPath(new URL('../../src/', import.meta.url));
const web = new URL('../../', import.meta.url);
const sites = readCapabilitySites(
  capabilitySitePaths.map((path) => readFileSync(new URL(path, web), 'utf8')),
);
const resolvers = new WeakMap();

export function capabilityBoundary(context, metric) {
  const { program, esTreeNodeToTSNodeMap } = context.sourceCode.parserServices ?? {};
  const used = new Map();
  if (program && !resolvers.has(program)) resolvers.set(program, capabilityResolver(program, root));
  const inspect = resolvers.get(program);
  return {
    violation(node) {
      const syntax = esTreeNodeToTSNodeMap?.get(node);
      if (!inspect || !syntax) return false;
      return inspect(syntax).some((site) => {
        if (site.metric !== metric || ['native', 'implementation'].includes(site.kind))
          return false;
        if (site.kind === 'unsupported') return true;
        const path = sourcePath(root, syntax.getSourceFile());
        const key = siteKey(path, metric, capabilityAnchor(syntax));
        const contract = sites.get(key);
        if (!contract?.lint && contract?.owner !== 'infrastructure') return true;
        const count = (used.get(key) ?? 0) + 1;
        used.set(key, count);
        return count > contract.count;
      });
    },
  };
}
