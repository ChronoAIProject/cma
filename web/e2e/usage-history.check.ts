import { expect, test, type Locator } from '@playwright/test';
import type { SandboxUsageEvent } from '@cma/client';
import { setupUsageRedesign } from './redesign-usage.fixture';

const sandboxId = 'sbx-redesign-0';
const longSandboxName = 'ResearchWorkspaceForQuarterlyPlanningAndCapacityValidation2026';
const allocation = { running: true, cpu_millis: 2000, memory_mib: 4096, disk_gib: 20 };
const interval: SandboxUsageEvent = {
  transaction_id: 'cma-usage:example:1',
  revision: 1,
  source_seq: 1,
  kind: 'checkpoint',
  started_at: 1_700_000_000,
  ended_at: 1_700_003_600,
  status: 'active',
  allocation,
  next_allocation: allocation,
  quantity: {
    uptime_seconds: 3600,
    cpu_core_hours: 2,
    memory_gib_hours: 4,
    disk_gib_hours: 20,
    cpu_millis_seconds: 7_200_000,
    memory_mib_seconds: 14_745_600,
    disk_gib_seconds: 72_000,
  },
};

async function expectDetailFits(dialog: Locator, detail: Locator) {
  const title = detail.getByRole('heading', { name: longSandboxName, exact: true });
  await expect(title).toBeVisible();
  const { textWidth, headingWidth } = await title.evaluate((heading) => {
    const titleText = document.createRange();
    titleText.selectNodeContents(heading);
    return {
      textWidth: titleText.getBoundingClientRect().width,
      headingWidth: heading.getBoundingClientRect().width,
    };
  });
  expect
    .soft(textWidth, 'the entire Sandbox title fits within the heading')
    .toBeLessThanOrEqual(headingWidth + 1);
  await expect
    .soft(dialog.locator('.modal__body'))
    .toHaveJSProperty(
      'scrollWidth',
      await dialog.locator('.modal__body').evaluate((body) => body.clientWidth),
    );
  expect
    .soft(
      await detail.evaluate((node) => {
        const bounds = node.getBoundingClientRect();
        return Array.from(node.children).every((child) => {
          const box = child.getBoundingClientRect();
          return box.left >= bounds.left && box.right <= bounds.right;
        });
      }),
    )
    .toBe(true);
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL Usage lifecycle history fits and recovers at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 1000 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      const { boundary, metrics } = await setupUsageRedesign(page, baseURL!, { theme });
      metrics.presentationRows = metrics.presentationRows!.map((row) =>
        row.sandbox_id === sandboxId ? { ...row, name: longSandboxName } : row,
      );
      let response: 'empty' | 'unavailable' | 'timeout' | 'populated' = 'empty';
      let releaseRequest!: () => void;
      const pending = new Promise<void>((resolve) => {
        releaseRequest = resolve;
      });
      const requests: string[] = [];
      await page.route('**/api/v1/usage/sandboxes/*/events**', async (route) => {
        requests.push(new URL(route.request().url()).pathname);
        if (response === 'unavailable')
          return route.fulfill({ status: 503, json: { status: 503, title: 'Unavailable' } });
        if (response === 'timeout') return route.abort('timedout');
        if (response === 'populated') await pending;
        return route.fulfill({
          json: { items: response === 'empty' ? [] : [interval], next: null },
        });
      });

      await page.goto('/usage');
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      const dialog = page.getByRole('dialog', { name: 'Your usage' });
      await dialog.getByRole('button', { name: longSandboxName, exact: true }).click();
      const detail = dialog.getByRole('region', { name: 'Sandbox usage details' });
      const toggle = detail.getByRole('button', { name: 'Lifecycle history' });
      const history = detail.getByRole('region', { name: 'Sandbox usage history' });
      const close = history.getByRole('button', { name: 'Close history' });
      const empty = history.getByText('No usage intervals recorded.');

      async function openHistory() {
        await toggle.press('Enter');
        await expect.soft(toggle).toHaveAttribute('aria-expanded', 'true', { timeout: 500 });
      }

      async function closeHistory() {
        await close.press('Enter');
        await expect(history).toHaveCount(0);
        await expect.soft(toggle).toBeFocused({ timeout: 500 });
        await expect.soft(toggle).toHaveAttribute('aria-expanded', 'false', { timeout: 500 });
        expect.soft(await toggle.evaluate((node) => node.matches(':focus-visible'))).toBe(true);
        for (const key of ['Tab', 'Shift+Tab']) {
          await page.keyboard.press(key);
          expect
            .soft(await dialog.evaluate((node) => node.contains(document.activeElement)))
            .toBe(true);
        }
      }

      await openHistory();
      await expect(empty).toBeVisible();
      await expect
        .poll(() =>
          empty.evaluate((node) => {
            const message = document.createRange();
            message.selectNodeContents(node);
            const text = message.getBoundingClientRect();
            for (
              let parent: HTMLElement | SVGElement | null = node;
              parent;
              parent = parent.parentElement
            ) {
              if (getComputedStyle(parent).overflowX === 'visible') continue;
              const left = parent.getBoundingClientRect().left + parent.clientLeft;
              if (text.left < left - 1 || text.right > left + parent.clientWidth + 1) return false;
            }
            return text.left >= 0 && text.right <= document.documentElement.clientWidth;
          }),
        )
        .toBe(true);
      await expectDetailFits(dialog, detail);
      await history.screenshot({ path: info.outputPath('history-empty.png') });
      await closeHistory();

      response = 'unavailable';
      await openHistory();
      const error = history.getByRole('alert');
      await expect(error).toContainText('History unavailable');
      await expect(history.getByRole('button', { name: 'Retry history' })).toBeVisible();
      await expect.soft(empty).toHaveCount(0, { timeout: 500 });
      await expectDetailFits(dialog, detail);
      await history.screenshot({ path: info.outputPath('history-unavailable.png') });
      await closeHistory();

      response = 'timeout';
      await openHistory();
      await expect(error).toContainText('History unavailable');
      await expect.soft(empty).toHaveCount(0, { timeout: 500 });
      response = 'populated';
      await history.getByRole('button', { name: 'Retry history' }).press('Enter');
      try {
        await expect(close).toBeFocused();
        await expect(history.getByRole('status')).toHaveText('Loading Usage intervals');
        await expect(error).toHaveCount(0);
        await expect(empty).toHaveCount(0);
      } finally {
        releaseRequest();
      }
      await expect(history.getByRole('cell', { name: 'Checkpoint' })).toBeVisible();
      await expectDetailFits(dialog, detail);
      const table = history.getByRole('region', { name: 'Usage intervals' });
      if (width === 390) {
        expect(
          await table.evaluate((node) => {
            node.scrollLeft = node.scrollWidth;
            return node.scrollLeft;
          }),
        ).toBeGreaterThan(0);
        await table.evaluate((node) => {
          node.scrollLeft = 0;
        });
      }
      await history.screenshot({ path: info.outputPath('history-populated.png') });
      expect(requests).toEqual(Array(4).fill(`/api/v1/usage/sandboxes/${sandboxId}/events`));
      expect(boundary.errors).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.writes).toEqual([]);
    });

    test(`LOCAL Usage keeps Sandbox details through a background refresh at ${width}px in ${theme} (#4889)`, async ({
      page,
      baseURL,
    }, info) => {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 1000 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      const { metrics } = await setupUsageRedesign(page, baseURL!, { theme });
      await page.clock.install();
      await page.route('**/api/v1/usage/sandboxes/*/events**', (route) =>
        route.fulfill({ json: { items: [interval], next: null } }),
      );
      let releaseRefresh!: () => void;
      const refresh = new Promise<void>((resolve) => {
        releaseRefresh = resolve;
      });
      let releasePage!: () => void;
      const replacementPage = new Promise<void>((resolve) => {
        releasePage = resolve;
      });
      let requestedPage = false;
      await page.route('**/api/v1/usage/metrics/reports/*/sandboxes?*', async (route) => {
        if (metrics.creates.length > 1) {
          requestedPage = true;
          await replacementPage;
        }
        return route.fallback();
      });
      let initialRead = true;
      let refreshedRead: string | undefined;
      const memberPath = `/sandboxes/${sandboxId}`;
      await page.route(`**/api/v1/usage/metrics/reports/*${memberPath}`, async (route) => {
        if (initialRead) {
          initialRead = false;
          return route.fallback();
        }
        refreshedRead = new URL(route.request().url()).pathname;
        await refresh;
        return route.fallback();
      });

      await page.goto('/usage');
      const dialog = page.getByRole('dialog', { name: 'Your usage' });
      await dialog.getByRole('button', { name: 'Example environment', exact: true }).click();
      const detail = dialog.getByRole('region', { name: 'Sandbox usage details' });
      const toggle = detail.getByRole('button', { name: 'Lifecycle history', exact: true });
      const history = detail.getByRole('region', { name: 'Sandbox usage history' });
      await toggle.click();
      await expect(history.getByRole('cell', { name: 'Checkpoint' })).toBeVisible();
      const closeHistory = history.getByRole('button', { name: 'Close history' });
      await closeHistory.scrollIntoViewIfNeeded();
      await closeHistory.focus();
      const body = dialog.locator('.modal__body');
      const inventory = dialog.getByRole('region', { name: 'Usage inventory' });
      const table = inventory.getByRole('table', { name: 'Sandbox inventory' });
      const tableNode = await table.elementHandle();
      const originalRow = inventory.getByRole('button', {
        name: 'Example environment',
        exact: true,
      });
      const scrollTop = await body.evaluate((node) => node.scrollTop);
      expect(scrollTop).toBeGreaterThan(0);
      metrics.presentationRows = metrics.presentationRows!.map((row) =>
        row.sandbox_id === sandboxId ? { ...row, name: 'Updated environment' } : row,
      );

      try {
        await page.clock.fastForward(60_001);
        await expect.poll(() => requestedPage).toBe(true);
        await expect(table).toBeAttached();
        expect(await tableNode?.evaluate((node) => node.isConnected)).toBe(true);
        await expect(originalRow).toBeDisabled();
        await expect(inventory.getByRole('table')).toHaveAttribute('aria-busy', 'true');
        await expect(inventory.getByRole('button', { name: 'Next usage page' })).toBeDisabled();
        await expect(closeHistory).toBeFocused();
        expect(
          Math.abs((await body.evaluate((node) => node.scrollTop)) - scrollTop),
        ).toBeLessThanOrEqual(1);
        releasePage();
        await expect(
          dialog.getByRole('button', { name: 'Updated environment', exact: true }),
        ).toBeVisible();
        await expect(detail).toBeVisible();
        await expect
          .poll(() => refreshedRead)
          .toMatch(/\/reports\/[^/]+\/sandboxes\/sbx-redesign-0$/);
        await expect(toggle).toHaveAttribute('aria-expanded', 'true');
        await expect(closeHistory).toBeFocused();
        await expect(
          detail.getByRole('heading', { name: 'Example environment', exact: true }),
        ).toBeVisible();
      } finally {
        releasePage();
        releaseRefresh();
      }

      await expect(
        detail.getByRole('heading', { name: 'Updated environment', exact: true }),
      ).toBeVisible();
      await expect(closeHistory).toBeFocused();
      await expect
        .poll(async () => Math.abs((await body.evaluate((node) => node.scrollTop)) - scrollTop))
        .toBeLessThanOrEqual(1);
      await page.screenshot({ path: info.outputPath('usage-detail-refreshed.png') });
      await closeHistory.press('Enter');
      await expect(history).toHaveCount(0);
      await expect(toggle).toHaveAttribute('aria-expanded', 'false');
      await toggle.press('Enter');
      await expect(history).toBeVisible();
    });
  }
}

for (const action of ['Sandbox row', 'Next page', 'Runtime details', 'Close details'] as const) {
  test(`LOCAL Usage refresh focus stays on the logical control for ${action}`, async ({
    page,
    baseURL,
  }) => {
    const { boundary, metrics } = await setupUsageRedesign(page, baseURL!);
    const admin = action === 'Runtime details';
    if (admin) await metrics.session(page, ['use_own_sandboxes', 'read_all_sandboxes']);
    if (action === 'Next page') metrics.presentationRows = undefined;
    await page.clock.install();

    let releasePage!: () => void;
    const replacementPage = new Promise<void>((resolve) => {
      releasePage = resolve;
    });
    let replacementRequested = false;
    await page.route('**/api/v1/**usage/metrics/reports/*/sandboxes?*', async (route) => {
      if (metrics.creates.length > 1) {
        replacementRequested = true;
        await replacementPage;
      }
      return route.fallback();
    });
    await page.goto(admin ? '/operations?tab=sandboxes' : '/usage');
    const inventory = page.getByRole('region', { name: 'Usage inventory' });
    const trigger = inventory.getByRole('button', {
      name:
        action === 'Next page'
          ? 'Next usage page'
          : admin
            ? 'Details for Example environment'
            : 'Example environment',
      exact: true,
    });
    if (admin) await trigger.press('Enter');
    const control = admin
      ? page
          .getByRole('dialog', { name: 'Sandbox details for Example environment', exact: true })
          .getByRole('button', { name: 'Runtime details for Example environment', exact: true })
      : trigger;
    const usageDetail = page.getByRole('region', { name: 'Sandbox usage details' });
    const runtimeDetail = page.getByRole('dialog', { name: 'Sandbox details', exact: true });
    await expect(control).toBeEnabled();
    await control.focus();
    await expect(control).toBeFocused();
    if (action === 'Close details') {
      await page.keyboard.press('Enter');
      await expect(usageDetail).toBeVisible();
    }
    try {
      await page.clock.fastForward(60_001);
      await expect.poll(() => replacementRequested).toBe(true);
      if (admin) await expect(trigger).toBeEnabled();
      await expect(control).toBeDisabled();
      if (action === 'Close details') {
        const close = usageDetail.getByRole('button', { name: 'Close usage details' });
        await close.focus();
        await page.keyboard.press('Enter');
      }
      await expect(control).toBeFocused();
      await page.keyboard.press('Enter');
      await page.keyboard.press('Space');
      await control.dispatchEvent('click');
      await expect(usageDetail).toHaveCount(0);
      await expect(runtimeDetail).toHaveCount(0);
      if (admin) {
        await expect(trigger).toHaveAttribute('aria-expanded', 'true');
        expect(boundary.unexpected).toEqual([]);
      }
      await expect(inventory.getByText(/50 per page · page 1$/)).toBeVisible();
      expect(metrics.reads.some((url) => url.searchParams.has('cursor'))).toBe(false);
      expect(boundary.writes).toEqual([]);
    } finally {
      releasePage();
    }
    await expect(control).toBeEnabled();
    await expect(control).toBeFocused();
  });
}
