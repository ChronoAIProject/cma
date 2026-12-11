import { expect } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { operationsAccessibilityTest } from './operations-a11y-matrix';

function holdResponse() {
  let release!: () => void;
  const pending = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { pending, release };
}

operationsAccessibilityTest(
  'Account export keeps focus through pagination and reopening',
  async ({ page, baseURL }) => {
    const local = new LocalStartup();
    await local.route(page, baseURL!);
    await page.route('**/auth/session', (route) =>
      route.fulfill({
        json: {
          authenticated: true,
          subject: 'local-owner',
          display_name: 'Local owner',
          capabilities: ['use_own_sandboxes'],
          privacy_export: true,
        },
      }),
    );
    const agents = Array.from({ length: 21 }, (_, index) => {
      const number = index + 1;
      return { id: `agt_${String(number).padStart(2, '0')}`, title: `Agent ${number}` };
    });
    const cursors: (string | null)[] = [];
    let firstPageResponse: Promise<void> | undefined;
    let nextPageResponse: Promise<void> | undefined;
    await page.route('**/api/v1/account/privacy-export**', async (route) => {
      const cursor = new URL(route.request().url()).searchParams.get('cursor');
      expect(route.request().method()).toBe('GET');
      if (cursor !== null) expect(cursor).toBe('agt_20');
      cursors.push(cursor);
      await (cursor === null ? firstPageResponse : nextPageResponse);
      await route.fulfill({
        json: {
          owner_subject: 'local-owner',
          data_class: 'retained_conversation',
          agents: cursor === null ? agents.slice(0, 20) : agents.slice(20),
          next: cursor === null ? 'agt_20' : null,
        },
      });
    });

    const navigation = page.getByRole('button', { name: 'Show navigation', exact: true });
    const account = page.getByRole('button', { name: /Account menu for/ });
    const dialog = page.getByRole('dialog', { name: 'Export account data' });
    const select = dialog.getByRole('combobox', { name: 'Agent' });
    const options = select.getByRole('option');
    const more = dialog.getByRole('button', { name: 'More Agents' });
    const loading = 'Loading your Agents…';
    const announcements = page
      .locator('[data-live-announcer] [aria-live="polite"]')
      .getByText(loading, { exact: true });
    const loadingMessage = dialog.getByText(loading, { exact: true });
    const openExport = async () => {
      await account.or(navigation).first().waitFor();
      if (!(await account.isVisible())) await navigation.click();
      await account.press('Enter');
      await page.getByRole('menuitem', { name: 'Export account data', exact: true }).press('Enter');
    };
    const closeExport = async () => {
      await page.keyboard.press('Escape');
      await expect(dialog).toHaveCount(0);
    };

    for (const input of ['pointer', 'keyboard']) {
      // Give both input methods a fresh query so each can exercise More Agents.
      await page.goto('/agent-manager');
      const requestStart = cursors.length;
      const firstPage = holdResponse();
      firstPageResponse = firstPage.pending;
      try {
        await openExport();
        await expect(loadingMessage).toBeVisible();
        await expect(announcements).toHaveCount(1);
        await expect.poll(() => cursors.slice(requestStart)).toEqual([null]);
      } finally {
        firstPage.release();
      }
      await expect(options).toHaveCount(20);
      await expect(select).toHaveValue('agt_01');
      const previousAnnouncements = await announcements.count();
      const nextPage = holdResponse();
      nextPageResponse = nextPage.pending;
      try {
        if (input === 'pointer') await more.click();
        else await more.press('Enter');
        await expect(loadingMessage).toBeVisible();
        await expect(announcements).toHaveCount(previousAnnouncements + 1);
        await expect(more).toBeFocused();
        await expect(more).toBeDisabled();
        await expect.poll(() => cursors.slice(requestStart)).toEqual([null, 'agt_20']);
      } finally {
        nextPage.release();
      }
      await expect(options).toHaveCount(21);
      await expect(select).toHaveValue('agt_01');
      await expect(more).toHaveCount(0);
      await expect(select).toBeFocused();
      if (input === 'pointer') await closeExport();
    }

    const requestStart = cursors.length;
    const previousAnnouncements = await announcements.count();
    const refresh = holdResponse();
    nextPageResponse = refresh.pending;
    // Let focus recovery settle on the native clock before replacing its frame scheduler.
    await page.evaluate(
      () => new Promise<void>((resolve) => requestAnimationFrame(() => resolve())),
    );
    const now = Date.now();
    await page.clock.install({ time: now });
    try {
      // Defer query disposal through the remount to exercise automatic pagination.
      await page.clock.pauseAt(now + 1000);
      try {
        // Queue real focus containment work before unmounting the dialog.
        await dialog.getByRole('button', { name: 'Close', exact: true }).first().focus();
        await select.focus();
        await closeExport();
        await openExport();
        await expect(loadingMessage).toBeVisible();
      } finally {
        await page.clock.resume();
      }
      await expect.poll(() => cursors.slice(requestStart)).toEqual([null, 'agt_20']);
      await expect(options).toHaveCount(21);
      await expect(more).toHaveCount(0);
      await expect(announcements).toHaveCount(previousAnnouncements + 1);
      await select.selectOption('agt_21');
      await select.focus();
    } finally {
      refresh.release();
    }
    await expect(loadingMessage).toHaveCount(0);
    await expect(options).toHaveCount(21);
    await expect(select).toHaveValue('agt_21');
    await expect(select).toBeFocused();
    await closeExport();
    await page.clock.runFor(32);
    expect(local.writes).toEqual([]);
    expect(local.unexpected).toEqual([]);
    expect(local.errors).toEqual([]);
  },
);

operationsAccessibilityTest(
  'Sandbox receipts return focus to View deletion status',
  async ({ page, baseURL }) => {
    const local = new LocalStartup();
    const completed = {
      ...local.sandbox,
      id: 'sbx_completed',
      status: 'retiring',
      name: 'Completed environment',
    };
    const stopped = {
      ...local.sandbox,
      id: 'sbx_stopped',
      status: 'retiring',
      name: 'Stopped environment',
      lifecycle: {
        pause: { allowed: false },
        revive: { allowed: false },
        result: {
          state: 'failed',
          code: 'retirement_retry_exhausted',
          continuing: false,
          actions: ['observe'],
        },
      },
    };
    await local.route(page, baseURL!);
    let confirmCompletion = false;
    await page.route(/\/api\/v1\/sandboxes(?:\?|$)/, (route) =>
      route.fulfill({
        json: { items: [local.sandbox, stopped, ...(confirmCompletion ? [] : [completed])] },
      }),
    );
    await page.addInitScript(
      (ids) => {
        for (const sandboxId of ids) {
          const request = {
            key: `receipt-${sandboxId}`,
            action: { kind: 'delete_sandbox', sandboxId },
            accepted: true,
          };
          localStorage.setItem(
            `cma:deletion-requests:local-owner:${request.key}`,
            JSON.stringify(request),
          );
        }
      },
      [completed.id, stopped.id],
    );
    for (const sandbox of [completed, stopped]) {
      await page.route(`**/api/v1/sandboxes/${sandbox.id}`, (route) => {
        expect(route.request().method()).toBe('GET');
        return route.fulfill({
          json: {
            ...sandbox,
            status: sandbox === completed && confirmCompletion ? 'retired' : sandbox.status,
          },
        });
      });
      await page.route(`**/api/v1/sandboxes/${sandbox.id}/events**`, (route) => {
        expect(route.request().method()).toBe('GET');
        return route.fulfill({ json: [] });
      });
    }

    await page.goto('/agent-manager');
    const trigger = page
      .getByRole('list', { name: 'Current notifications' })
      .getByRole('button', { name: 'View deletion status', exact: true });
    const recovery = page.getByRole('button', { name: 'View deletion receipts', exact: true });
    const focusTarget = page.viewportSize()?.width === 390 ? trigger : recovery;
    const progress = page.getByRole('dialog', { name: 'Deletion progress', exact: true });
    await trigger.focus();
    for (const receipt of [
      { sandbox: completed, title: 'Sandbox deleted', dismiss: 'Done' },
      { sandbox: stopped, title: 'Sandbox deletion stopped', dismiss: 'Close' },
    ]) {
      await page.keyboard.press('Enter');
      const row = progress.getByRole('listitem').filter({ hasText: receipt.sandbox.name });
      await expect(row.getByText(receipt.sandbox.name, { exact: true })).toBeVisible();
      confirmCompletion = true;
      await row.getByRole('button').press('Enter');
      const dialog = page.getByRole('dialog', { name: receipt.title });
      await expect(dialog).toBeVisible();
      if (receipt.dismiss === 'Done') await dialog.getByText('Cleanup progress').press('Enter');
      await dialog
        .locator('.modal__footer')
        .getByRole('button', { name: receipt.dismiss })
        .press('Enter');
      await expect(dialog).toHaveCount(0);
      await expect(focusTarget).toBeFocused();
    }
    expect(local.writes).toEqual([]);
    expect(local.unexpected).toEqual([]);
    expect(local.errors).toEqual([]);
  },
);
