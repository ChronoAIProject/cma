export const capabilitySitePaths = ['cancellation', 'focus', 'navigation'].map(
  (name) => `scripts/migration-${name}-sites.json`,
);

export function siteKey(path, metric, anchor) {
  return JSON.stringify([path, metric, anchor]);
}

export function readCapabilitySites(contents) {
  const entries = contents.flatMap((content) => {
    if (content === undefined) return [];
    const values = JSON.parse(content);
    if (!Array.isArray(values)) throw new Error('Capability sites must be an array.');
    return values;
  });
  const sites = new Map();
  for (const entry of entries) {
    const { path, metric, anchor, owner, reason, count = 1, lint = false, tests } = entry ?? {};
    const key = siteKey(path, metric, anchor);
    if (
      typeof path !== 'string' ||
      !/^(?:[\w.-]+\/)*[\w.-]+\.tsx?$/.test(path) ||
      path.split('/').some((part) => part === '..' || part === '.') ||
      !['focus', 'abortController'].includes(metric) ||
      typeof anchor !== 'string' ||
      !anchor.trim() ||
      typeof reason !== 'string' ||
      !reason.trim() ||
      !['caller', 'navigation', 'infrastructure', 'exception'].includes(owner) ||
      !Number.isSafeInteger(count) ||
      count <= 0 ||
      typeof lint !== 'boolean' ||
      (owner === 'infrastructure' &&
        (!Array.isArray(tests) ||
          !tests.length ||
          tests.some(
            (test) =>
              typeof test !== 'string' ||
              (!test.endsWith('.test.tsx') && !test.endsWith('.test.ts')),
          ))) ||
      sites.has(key)
    )
      throw new Error(`Invalid capability site: ${key}.`);
    sites.set(key, { ...entry, count, lint });
  }
  return sites;
}
