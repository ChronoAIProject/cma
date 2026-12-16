// @vitest-environment node
import { expect, it } from 'vitest';
import type { BuildOptions } from 'vite';
import config from '../vite.config';

function resolverForBuild() {
  const build: BuildOptions | undefined = config({ command: 'build', mode: 'production' }).build;
  const preload = build?.modulePreload;
  if (!preload || !preload.resolveDependencies) throw new Error('Missing module preload resolver');
  return preload.resolveDependencies;
}

it('removes only the current HTML entry from a lazy dependency list', () => {
  const first = resolverForBuild();
  const second = resolverForBuild();
  const html = { hostType: 'html', hostId: 'index.html' } as const;
  const js = { hostType: 'js', hostId: 'assets/MetricsDashboard-DC2468ab.js' } as const;
  const chart = 'assets/usageChartLibrary-CD1234ab.js';
  const entry = 'assets/index-AB1234cd.js';
  const otherEntry = 'assets/index-EF5678gh.js';
  const style = 'assets/chart-GH1234ab.css';
  const deps = [chart, entry, otherEntry, style];

  expect(first(chart, deps, js)).toBe(deps);
  expect(first(entry, deps, html)).toBe(deps);
  expect(second(chart, deps, js)).toBe(deps);
  expect(second(otherEntry, deps, html)).toBe(deps);
  expect(first(chart, deps, js)).toEqual([chart, otherEntry, style]);
  expect(second(chart, deps, js)).toEqual([chart, entry, style]);
  expect(first('assets/editor-HI9012ab.js', [otherEntry, style], js)).toEqual([otherEntry, style]);
  expect(deps).toEqual([chart, entry, otherEntry, style]);
});

it.each([
  ['entry first', [0, 1]],
  ['application first', [1, 0]],
] as const)('skips the running entry with JavaScript chunks processed %s', (_name, order) => {
  const resolve = resolverForBuild();
  const entry = 'assets/index-AB1234cd.js';
  const application = 'assets/init-CD1234ab.js';
  const route = 'assets/AgentRoutes-AB1234cd.js';
  const vendor = 'assets/vendor-EF5678gh.js';
  const chunks = [
    { hostId: entry, target: application },
    { hostId: application, target: route },
  ] as const;
  expect(resolve(entry, [vendor], { hostType: 'html', hostId: 'index.html' })).toEqual([vendor]);
  for (const index of order) {
    const { hostId, target } = chunks[index];
    expect(resolve(target, [target, entry, vendor], { hostId, hostType: 'js' })).toEqual([
      target,
      vendor,
    ]);
  }
});
