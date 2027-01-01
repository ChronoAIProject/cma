import { expect, test, type Locator, type Page } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';

const empty = 'No matching tasks';
const matching = 'Showing 1 task on this page.';

async function openInventory(page: Page, baseURL: string, width: number, theme: string) {
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL);
  await page.setViewportSize({ width, height: 900 });
  await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
  const row = {
    agent_id: boundary.agent.id,
    title: 'Example Agent',
    status: 'ready',
    creation_origin: 'manual',
    created_at: localTime,
    updated_at: localTime,
  };
  let readOutcome: 'success' | 'error' = 'success';
  let pause: Promise<void> | undefined;
  let reads = 0;
  await page.route('**/api/v1/agents/provenance?*', async (route) => {
    reads += 1;
    const status = new URL(route.request().url()).searchParams.get('status');
    await pause;
    if (readOutcome === 'error' || status === 'failed') return route.abort('failed');
    return route.fulfill({ json: { items: status === 'starting' ? [] : [row] } });
  });
  const initial = page.waitForResponse(
    (response) => new URL(response.url()).pathname === '/api/v1/agents/provenance' && response.ok(),
  );
  await Promise.all([initial, page.goto('/agents')]);
  await expect(page.locator('body')).toHaveCSS('color-scheme', theme);
  const inventory = page.getByRole('region', { name: 'Personal tasks', exact: true });
  const result = inventory.getByRole('link', { name: row.title });
  await expect(result).toBeVisible();
  return {
    boundary,
    inventory,
    result,
    readCount: () => reads,
    holdRead(outcome: 'success' | 'error') {
      readOutcome = outcome;
      let release!: () => void;
      pause = new Promise<void>((resolve) => {
        release = resolve;
      });
      return release;
    },
  };
}

async function expectVisibleFocus(control: Locator) {
  await expect(control.and(control.page().locator(':focus-visible'))).toBeFocused();
  await expect(control).toBeInViewport();
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark']) {
    test(`LOCAL Agents retry gives keyboard focus a persistent target at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      const { boundary, inventory, result, readCount, holdRead } = await openInventory(
        page,
        baseURL!,
        width,
        theme,
      );
      const refresh = inventory.getByRole('button', { name: 'Refresh', exact: true });
      const loading = inventory.getByRole('status', { name: 'Loading tasks' });
      const alert = inventory.getByRole('alert');
      const retry = inventory.getByRole('button', { name: 'Try again' });
      const scope = inventory.getByRole('button', { name: 'Scope' });
      const initialReads = readCount();
      const resultBounds = await result.boundingBox();
      const firstFailure = holdRead('error');
      await refresh.press('Enter');
      await expect.poll(readCount).toBe(initialReads + 1);
      await expect(loading).toBeVisible();
      await expect(loading).toHaveText('Loading tasks');
      await expect(result).toBeVisible();
      expect(await result.boundingBox()).toEqual(resultBounds);
      firstFailure();
      await expect(alert).toBeVisible();
      await expectVisibleFocus(refresh);

      const alertBounds = await alert.boundingBox();
      const secondFailure = holdRead('error');
      await retry.press('Enter');
      await expect.poll(readCount).toBe(initialReads + 2);
      await expect(loading).toBeVisible();
      await expect(retry).toBeDisabled();
      expect(await alert.boundingBox()).toEqual(alertBounds);
      await expectVisibleFocus(refresh);
      secondFailure();
      await expect(alert).toBeVisible();
      await expect(loading).toHaveCount(0);
      await expect(retry).toBeEnabled();
      await expectVisibleFocus(refresh);
      await page.keyboard.press('Tab');
      await expectVisibleFocus(scope);
      for (const name of ['Creation origin', 'Task status', 'Channel activity']) {
        await page.keyboard.press('Tab');
        await expect(inventory.getByRole('button', { name, exact: true })).toBeFocused();
      }
      await page.keyboard.press('Tab');
      await expectVisibleFocus(retry);

      const recover = holdRead('success');
      await page.keyboard.press('Enter');
      await expect(loading).toBeVisible();
      await expectVisibleFocus(refresh);
      recover();
      await expect(result).toBeVisible();
      await expectVisibleFocus(refresh);

      const anotherFailure = holdRead('error');
      await refresh.press('Enter');
      await expect(loading).toBeVisible();
      anotherFailure();
      await expect(alert).toBeVisible();
      await expectVisibleFocus(refresh);
      const recoverAfterTab = holdRead('success');
      await retry.press('Enter');
      await expect(loading).toBeVisible();
      await expectVisibleFocus(refresh);
      await page.keyboard.press('Tab');
      await expectVisibleFocus(scope);
      await page.keyboard.press('Tab');
      const creation = inventory.getByRole('button', { name: 'Creation origin' });
      await expectVisibleFocus(creation);
      recoverAfterTab();
      await expect(result).toBeVisible();
      await expect(loading).toHaveCount(0);
      await expectVisibleFocus(creation);
      expect(readCount()).toBe(initialReads + 5);
      expect(boundary.unexpected).toEqual([]);
    });

    test(`LOCAL Agents announces filter results at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      const { boundary, inventory, result } = await openInventory(page, baseURL!, width, theme);
      const filter = inventory.getByRole('button', { name: 'Task status' });
      const status = inventory.locator('[role="status"][aria-live="polite"][aria-atomic="true"]');
      await expect(status).toHaveText(matching);
      const liveRegion = await status.elementHandle();
      for (const option of ['Starting', 'Ready', 'Needs attention']) {
        await filter.press('Enter');
        await page.getByRole('option', { name: option, exact: true }).press('Enter');
        await expect(filter).toHaveText(option);
        await expectVisibleFocus(filter);
        if (option === 'Starting') {
          await expect(status).toHaveText(empty);
          await expect(status).toBeVisible();
          await expect(inventory.getByText(empty, { exact: true })).toHaveCount(1);
          await expect(result).toHaveCount(0);
        } else if (option === 'Ready') {
          await expect(status).toHaveText(matching);
          await expect(result).toBeVisible();
        } else {
          await expect(inventory.getByRole('alert')).toBeVisible();
          await expect(status).toBeEmpty();
          await expect(result).toHaveCount(0);
        }
        expect(await status.evaluate((element, original) => element === original, liveRegion)).toBe(
          true,
        );
        await expectVisibleFocus(filter);
      }
      expect(boundary.unexpected).toEqual([]);
    });
  }
}
