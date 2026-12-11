import { writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { expect, test, type Page } from '@playwright/test';
import { assertPageSafe, readOnlyGuard } from './security';
import { allowStagingAgentReadiness } from './staging-smoke-connections';
import { allowStagingUsageReads } from './staging-smoke-usage';

async function open(page: Page, path: string) {
  const response = await page.goto(path, { waitUntil: 'domcontentloaded' });
  if (!response?.ok()) throw new Error('Page navigation failed');
}

async function agents(page: Page) {
  await open(page, '/agents');
  const main = page.getByRole('main');
  await expect(main.getByRole('heading', { name: 'Agents', exact: true })).toBeVisible();
  const rows = main.getByRole('list', { name: 'Agents in this scope' });
  const empty = main.getByText('No Agents match this scope and these filters.', { exact: true });
  await expect(rows.or(empty)).toBeVisible();
  const link = rows.locator('a[href^="/agents/"]').first();
  return (await link.count()) ? link.getAttribute('href') : null;
}

async function smokeUsage(page: Page, baseURL: string, admin: boolean, blocked: string[]) {
  await allowStagingUsageReads(page, baseURL, admin, blocked);
  await open(page, admin ? '/operations' : '/usage');
  const surface = admin
    ? page.getByRole('region', { name: 'Sandbox resource dashboard', exact: true })
    : page.getByRole('dialog', { name: 'Your usage', exact: true });
  await expect(surface.locator('[data-usage-state="committed"]')).toBeVisible();
}

type Result = { step: string; screenshot?: string; failure?: string };

test('Read-only staging smoke', async ({ context, baseURL }, info) => {
  if (!baseURL) throw new Error('Staging smoke requires a base URL');
  const evidence = dirname(info.project.outputDir);
  const results: Result[] = [];
  const blocked: string[] = [];
  await context.route('**/*', async (route) => {
    const request = route.request();
    const url = new URL(request.url());
    if (!request.isNavigationRequest()) return route.fallback();
    // Authentication redirects can change server state even on GET.
    if (url.origin !== baseURL || url.pathname.startsWith('/auth/')) {
      blocked.push('navigation');
      return route.abort('blockedbyclient');
    }
    const response = await route.fetch({ maxRedirects: 0, timeout: 15_000 }).catch(() => null);
    if (response === null || (response.status() >= 300 && response.status() < 400)) {
      return route.abort('blockedbyclient');
    }
    await route.fulfill({ response });
  });
  await readOnlyGuard(context, blocked);
  await context.routeWebSocket('**/*', async (socket) => {
    blocked.push('websocket');
    await socket.close();
  });

  const check = async (step: string, file: string, run: (page: Page) => Promise<void>) => {
    const page = await context.newPage();
    const offset = blocked.length;
    let pageError = false;
    let failure = 'Page or readiness check failed';
    page.on('pageerror', () => {
      pageError = true;
    });
    try {
      await run(page);
      failure = 'Evidence capture failed';
      await assertPageSafe(page, baseURL, []);
      const screenshot = await page.screenshot({
        animations: 'disabled',
        mask: [page.locator('.agent-surface__conversation')],
        timeout: 5_000,
      });
      await page.close();
      if (blocked.length !== offset) throw new Error('Blocked request');
      if (pageError) throw new Error('Browser error');
      writeFileSync(join(evidence, file), screenshot, { mode: 0o600, flag: 'wx' });
      results.push({ step, screenshot: file });
    } catch {
      // Retain only fixed diagnostics. Browser errors can contain private URLs or data.
      results.push({
        step,
        failure:
          blocked.length !== offset
            ? 'Blocked a non-read request or navigation'
            : pageError
              ? 'Application raised a browser error'
              : failure,
      });
    } finally {
      if (!page.isClosed()) await page.close();
    }
  };

  let agentPath: string | null = null;
  await check('Agents list', 'agents-list.png', async (page) => {
    agentPath = await agents(page);
  });
  if (agentPath && /^\/agents\/[^/?#]+$/.test(agentPath)) {
    const path: string = agentPath;
    await check('Agent detail', 'agent-detail.png', async (page) => {
      await allowStagingAgentReadiness(page, baseURL, path, blocked);
      await open(page, path);
      await expect(
        page.getByRole('button', { name: 'More Agent actions', exact: true }),
      ).toBeVisible();
    });
  } else {
    results.push({ step: 'Agent detail', failure: 'An existing Agent in the list is required' });
  }
  await check('Operations overview', 'operations.png', (page) =>
    smokeUsage(page, baseURL, true, blocked),
  );
  await check('Usage', 'usage.png', (page) => smokeUsage(page, baseURL, false, blocked));
  await check('Event Gateway channels', 'event-gateway.png', async (page) => {
    await open(page, '/event-gateway');
    const channels = page.getByRole('tree', { name: 'Channels', exact: true });
    const empty = page
      .getByRole('region', { name: 'Channels', exact: true })
      .getByText('No channels yet.', { exact: true });
    await expect(channels.getByRole('treeitem').first().or(empty)).toBeVisible();
  });
  await check('Artifacts list', 'artifacts.png', async (page) => {
    await open(page, '/artifacts');
    const artifacts = page.getByRole('region', { name: 'Artifacts', exact: true });
    const card = artifacts.locator('a[href^="/artifacts/"]').first();
    const empty = artifacts.getByText('A place for your next idea', { exact: true });
    await expect(card.or(empty)).toBeVisible();
    await expect(artifacts.locator('.document-gallery')).toHaveAttribute('aria-busy', 'false');
  });

  const table = [
    '| Surface | Result | Evidence |',
    '| --- | --- | --- |',
    ...results.map(({ step, screenshot, failure }) =>
      screenshot
        ? `| ${step} | PASS | [${screenshot}](${screenshot}) |`
        : `| ${step} | FAIL | ${failure} |`,
    ),
    '',
  ].join('\n');
  writeFileSync(join(evidence, 'summary.md'), table, { mode: 0o600, flag: 'wx' });
  console.info(`\n${table}\nPrivate evidence: ${evidence}`);
  expect(
    results.every(({ screenshot }) => screenshot !== undefined),
    'See smoke summary',
  ).toBe(true);
});
