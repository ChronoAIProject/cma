import { expect } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { operationsAccessibilityTest } from './operations-a11y-matrix';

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
    let pending: Promise<void>;
    let pendingInitial: Promise<void>;
    let continuations = 0;
    await page.route('**/api/v1/account/privacy-export**', async (route) => {
      const cursor = new URL(route.request().url()).searchParams.get('cursor');
      expect(route.request().method()).toBe('GET');
      if (cursor !== null) {
        expect(cursor).toBe('agt_20');
        continuations++;
        await pending;
      } else await pendingInitial;
      await route.fulfill({
        json: {
          owner_subject: 'local-owner',
          data_class: 'retained_conversation',
          agents: cursor === null ? agents.slice(0, 20) : agents.slice(20),
          next: cursor === null ? 'agt_20' : null,
        },
      });
    });

    await page.goto('/agent-manager');
    const navigation = page.getByRole('button', { name: 'Show navigation', exact: true });
    const account = page.getByRole('button', { name: /Account menu for/ });
    const loading = 'Loading your Agents…';
    const announcements = page
      .locator('[data-live-announcer] [aria-live="polite"]')
      .getByText(loading, { exact: true });
    await account.or(navigation).first().waitFor();
    for (const [index, input] of ['pointer', 'keyboard'].entries()) {
      if (!(await account.isVisible())) await navigation.click();
      await account.press('Enter');
      let releaseInitial!: () => void;
      pendingInitial = new Promise<void>((resolve) => {
        releaseInitial = resolve;
      });
      const beforeOpen = await announcements.count();
      await page.getByRole('menuitem', { name: 'Export account data', exact: true }).press('Enter');
      const dialog = page.getByRole('dialog', { name: 'Export account data' });
      try {
        await expect(dialog.getByText(loading, { exact: true })).toBeVisible();
        await expect(announcements).toHaveCount(beforeOpen + 1);
      } finally {
        releaseInitial();
      }
      const select = dialog.getByRole('combobox', { name: 'Agent' });
      const more = dialog.getByRole('button', { name: 'More Agents' });
      let releaseContinuation!: () => void;
      pending = new Promise<void>((resolve) => {
        releaseContinuation = resolve;
      });
      await expect(select).toHaveValue('agt_01');
      const previousAnnouncements = await announcements.count();
      if (input === 'pointer') await more.click();
      else await more.press('Enter');
      try {
        await expect(dialog.getByText(loading, { exact: true })).toBeVisible();
        await expect(announcements).toHaveCount(previousAnnouncements + 1);
        await expect(more).toBeFocused();
        await expect(more).toBeDisabled();
        await expect.poll(() => continuations).toBe(index + 1);
      } finally {
        releaseContinuation();
      }
      await expect(select.getByRole('option')).toHaveCount(21);
      await expect(select).toHaveValue('agt_01');
      await expect(more).toHaveCount(0);
      await expect(select).toBeFocused();
      await page.keyboard.press('Escape');
      await expect(dialog).toHaveCount(0);
    }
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
      status: 'retired',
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
        return route.fulfill({ json: sandbox });
      });
      await page.route(`**/api/v1/sandboxes/${sandbox.id}/events**`, (route) => {
        expect(route.request().method()).toBe('GET');
        return route.fulfill({ json: [] });
      });
    }

    await page.goto('/agent-manager');
    const trigger = page.getByRole('button', { name: 'View deletion status', exact: true });
    const progress = page.getByRole('dialog', { name: 'Deletion progress', exact: true });
    for (const receipt of [
      { sandbox: completed, title: 'Sandbox deleted', dismiss: 'Done' },
      { sandbox: stopped, title: 'Sandbox deletion stopped', dismiss: 'Close' },
    ]) {
      await trigger.press('Enter');
      await progress
        .getByRole('listitem')
        .filter({ hasText: receipt.sandbox.id })
        .getByRole('button')
        .press('Enter');
      const dialog = page.getByRole('dialog', { name: receipt.title });
      await expect(dialog).toBeVisible();
      if (receipt.dismiss === 'Done') await dialog.getByText('Cleanup progress').press('Enter');
      await dialog
        .locator('.modal__footer')
        .getByRole('button', { name: receipt.dismiss })
        .press('Enter');
      await expect(dialog).toHaveCount(0);
      await expect(trigger).toBeFocused();
    }
    expect(local.writes).toEqual([]);
    expect(local.unexpected).toEqual([]);
    expect(local.errors).toEqual([]);
  },
);
