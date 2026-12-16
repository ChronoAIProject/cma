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

it('removes only the current HTML entry when the chart library is the lazy target', () => {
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
  expect(first('assets/editor-HI9012ab.js', deps, js)).toBe(deps);
  expect(first('assets/usageChartLibrary-not-a-hash.js.map', deps, js)).toBe(deps);
  expect(deps).toEqual([chart, entry, otherEntry, style]);
});

it('does not preload the executing HTML entry again when it starts the application', () => {
  const resolve = resolverForBuild();
  const entry = 'assets/index-AB1234cd.js';
  const application = 'assets/init-CD1234ab.js';
  const deps = [application, entry, 'assets/vendor-EF5678gh.js', 'assets/application-GH1234ab.css'];
  const js = { hostType: 'js', hostId: entry } as const;

  expect(resolve(application, deps, js)).toBe(deps);
  expect(resolve(entry, deps, { hostType: 'html', hostId: 'index.html' })).toBe(deps);
  expect(resolve(application, deps, js)).toEqual([deps[0], deps[2], deps[3]]);
  const route = 'assets/AgentRoutes-AB1234cd.js';
  expect(resolve(route, [route, entry, deps[2]], { ...js, hostId: application })).toEqual([
    route,
    deps[2],
  ]);
  expect(resolve(application, deps, { ...js, hostId: 'assets/another-HI9012ab.js' })).toBe(deps);
});
