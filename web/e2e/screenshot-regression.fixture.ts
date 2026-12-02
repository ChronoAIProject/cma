import { expect, test as base } from '@playwright/test';
import axe from 'axe-core';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { dirname, join } from 'node:path';

type Appearance = 'light' | 'dark';
type Capture = (name: string, options?: { fullPage?: boolean; audit?: boolean }) => Promise<void>;

export const test = base.extend<{
  appearance: Appearance;
  openFixturePage: (path: string) => Promise<void>;
  capture: Capture;
}>({
  appearance: async ({ page, colorScheme, baseURL }, provide, { config }) => {
    const githubLinux = process.platform === 'linux' && process.env.GITHUB_ACTIONS === 'true';
    const event = process.env.GITHUB_EVENT_NAME;
    const updatesAllowed =
      githubLinux &&
      ((event === 'pull_request' && config.updateSnapshots === 'missing') ||
        (event === 'workflow_dispatch' && config.updateSnapshots === 'all'));
    if (config.updateSnapshots !== 'none' && !updatesAllowed) {
      throw new Error('Generate missing baselines in PR CI or update baselines in manual CI.');
    }
    if (colorScheme !== 'light' && colorScheme !== 'dark') {
      throw new Error('Screenshot projects require a fixed light or dark color scheme.');
    }
    await page.route('**/*', (route) =>
      new URL(route.request().url()).origin === baseURL ? route.continue() : route.abort(),
    );
    await page.clock.setFixedTime(new Date('2026-10-29T10:00:00Z'));
    await page.addInitScript((theme) => localStorage.setItem('cma:appearance', theme), colorScheme);
    await provide(colorScheme);
  },
  openFixturePage: async ({ page, baseURL }, provide) => {
    await provide(async (path) => {
      // Register after the scenario routes because LocalStartup continues unmatched requests.
      await page.route(
        (url) => url.origin === baseURL && url.pathname === '/src/data/QueryDevtools.tsx',
        (route) =>
          route.fulfill({
            contentType: 'application/javascript',
            body: 'export default function QueryDevtools() { return null; }',
          }),
      );
      await page.goto(path);
    });
  },
  capture: async ({ page, appearance }, provide, info) => {
    await provide(async (name, { fullPage = false, audit = true } = {}) => {
      await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(
        appearance === 'dark' ? 1 : 0,
      );
      await expect(page.getByRole('button', { name: 'Open Tanstack query devtools' })).toHaveCount(
        0,
      );
      await page.evaluate(() => document.fonts.ready.then(() => undefined));
      const variant = `${name}-${info.project.name}`;
      await expect.soft(page).toHaveScreenshot(`${variant}.png`, { fullPage });
      if (!audit) return;

      await page.addScriptTag({ content: axe.source });
      const results = await page.evaluate(async () => {
        const engine = (window as unknown as { axe: typeof axe }).axe;
        const { violations, incomplete } = await engine.run({
          runOnly: {
            type: 'tag',
            values: ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa', 'best-practice'],
          },
        });
        const summarize = (rules: typeof violations) =>
          rules.map(({ id, nodes }) => ({
            id,
            nodes: nodes.map(({ target, failureSummary }) => ({ target, failureSummary })),
          }));
        return { violations: summarize(violations), incomplete: summarize(incomplete) };
      });
      const count = results.violations.length;
      const report = {
        state: name,
        project: info.project.name,
        version: axe.version,
        count,
        ...results,
      };
      const reportPath = info.outputPath(`${variant}.axe.json`);
      await writeFile(reportPath, `${JSON.stringify(report, null, 2)}\n`);
      await info.attach('axe', { path: reportPath, contentType: 'application/json' });
      await compareAxeCount(
        join(dirname(info.snapshotPath(`${variant}.png`)), `${variant}.axe.json`),
        count,
        info.config.updateSnapshots,
      );
    });
  },
});

async function compareAxeCount(
  path: string,
  count: number,
  updates: 'all' | 'changed' | 'missing' | 'none',
) {
  const stored = await readFile(path, 'utf8').catch((error: NodeJS.ErrnoException) => {
    if (error.code !== 'ENOENT') throw error;
    return undefined;
  });
  if (updates === 'all' || (updates === 'missing' && stored === undefined)) {
    await mkdir(dirname(path), { recursive: true });
    await writeFile(path, `${count}\n`);
  }
  if (updates === 'all') return;
  if (stored === undefined) {
    if (process.env.GITHUB_ACTIONS === 'true') {
      expect.soft(stored, 'Commit the reviewed axe count to establish the baseline').toBeDefined();
    }
    return;
  }
  const baseline: unknown = JSON.parse(stored);
  if (typeof baseline !== 'number' || !Number.isSafeInteger(baseline) || baseline < 0) {
    throw new Error('The axe baseline must contain a nonnegative integer.');
  }
  expect
    .soft(count, 'The number of axe violations for this state increased')
    .toBeLessThanOrEqual(baseline);
}
