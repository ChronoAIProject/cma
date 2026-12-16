import { EventEmitter } from 'node:events';
import { setTimeout as wait } from 'node:timers/promises';
import { mkdir, writeFile } from 'node:fs/promises';
import { dirname } from 'node:path';
import { expect, test, type Page } from '@playwright/test';
import { recordReadActivity } from './fe-auth-reads.diagnostics';
import { registerQueueRenewalCases } from './fe-auth-reads-queue.cases';
import {
  agentPath,
  checkIdleReadBudget,
  heldResponse,
  layoutResult,
  recordLayout,
  routeSettledConversation,
  settledReply,
  watchLandmarks,
} from './fe-auth-reads.fixture';

const visualViewports = [
  { width: 1440, height: 900 },
  { width: 390, height: 844 },
] as const;
const themes = ['light', 'dark'] as const;

for (const cancellation of ['net::ERR_ABORTED', 'NS_BINDING_ABORTED']) {
  test(`fails on a transport error and permits the hidden stream abort (${cancellation})`, () => {
    const origin = 'http://localhost';
    const page = new EventEmitter();
    const activity = recordReadActivity(page as unknown as Page, origin);
    const request = (path: string, errorText: string) => ({
      url: () => `${origin}${path}`,
      method: () => 'GET',
      failure: () => ({ errorText }),
    });
    const stream = request('/api/v2/agents/agt_contract/events', cancellation);
    page.emit('request', stream);
    activity.expectCancellation('hidden');
    page.emit('requestfailed', stream);
    expect(activity.diagnostics().expectedRequestFailures).toEqual([
      { category: 'aborted', phase: 'hidden', route: '/api/v2/agents/:agent/events' },
    ]);
    activity.assertClean();

    const sandbox = request('/api/v1/sandboxes/sbx_route', 'net::ERR_CONNECTION_RESET');
    page.emit('request', sandbox);
    page.emit('requestfailed', sandbox);
    expect(() => activity.assertClean()).toThrow('connection-reset');
  });
}

test('keeps the visible and hidden idle conversation within the read budget', checkIdleReadBudget);

test('waits for the account response before resuming the settled conversation', async ({
  page,
  baseURL,
}, info) => {
  await checkIdleReadBudget({ page, baseURL }, info, 'held');
});

registerQueueRenewalCases();

test.describe('layout and false-status regressions', () => {
  test('keeps conversation landmarks fixed when raw history export fails', async ({
    page,
    baseURL,
  }, info) => {
    await recordLayout(page);
    const { close, activity } = await routeSettledConversation(page, baseURL!);
    const { ready, release } = heldResponse();
    await page.route('**/api/v1/agents/agt_contract/history', async (route) => {
      await ready;
      activity.expectFailure(route, 503);
      await route.fulfill({
        status: 503,
        json: { code: 'history_export_unavailable', detail: 'Private upstream details' },
      });
    });
    try {
      await page.goto(agentPath);
      await expect(page.getByText(settledReply)).toBeVisible();
      await page
        .getByRole('button', { name: /Options for/ })
        .first()
        .click();
      await page.getByRole('menuitem', { name: 'Export raw history' }).click();
      await watchLandmarks(page, [
        '.agent-composer',
        '#agent-manager-main',
        '.sidebar__navigation',
      ]);
      await wait(250);
      release();
      const notifications = page.getByRole('region', { name: 'Notifications' });
      await expect(notifications).toHaveCount(1);
      await expect(
        notifications.getByRole('list', { name: 'Current notifications' }),
      ).toContainText('Couldn’t export the conversation. Try again.');
      await expect(page.getByText('Private upstream details')).toHaveCount(0);
      await expect(page.locator('#agent-manager-main .console__action-error')).toHaveCount(0);
      await notifications.getByRole('button', { name: 'Dismiss notification' }).click();
      await wait(250);
      const layout = await layoutResult(page);
      await info.attach('console-feedback-layout', {
        contentType: 'application/json',
        body: JSON.stringify(layout),
      });
      expect(layout.cls).toBeLessThanOrEqual(0.01);
      expect(Math.max(...Object.values(layout.drift))).toBeLessThanOrEqual(1);
    } finally {
      release();
      await close();
    }
  });

  test('settles a refused sidebar scope check without moving navigation', async ({
    page,
    baseURL,
  }) => {
    await recordLayout(page);
    const { close, activity } = await routeSettledConversation(page, baseURL!);
    const { ready, release } = heldResponse();
    await page.route('**/api/v1/resource-access/agent/agt_contract', async (route) => {
      await ready;
      activity.expectFailure(route, 403);
      await route.fulfill({ status: 403, json: { detail: 'Private upstream details' } });
    });
    try {
      await page.goto(agentPath);
      const create = page.getByRole('button', { name: 'New agent', exact: true });
      await expect(create).toHaveAttribute('aria-busy', 'true');
      await watchLandmarks(page, ['.sidebar__navigation', '.sidebar__agent-button']);
      await wait(250);
      release();
      await expect(create).not.toHaveAttribute('aria-busy', 'true');
      await expect(create).toBeDisabled();
      await expect(create).toHaveAccessibleDescription(
        'You don’t have access to this view. Open Agent Manager to create an Agent.',
      );
      await wait(250);
      const sidebar = await layoutResult(page);
      expect(Math.max(...Object.values(sidebar.drift))).toBeLessThanOrEqual(1);
      await expect(page.getByText('Private upstream details')).toHaveCount(0);
    } finally {
      release();
      await close();
    }
  });

  test('keeps the Sandbox header stable through retry and access revocation', async ({
    page,
    baseURL,
  }) => {
    await recordLayout(page);
    const { fixture, close, activity } = await routeSettledConversation(page, baseURL!);
    const initial = heldResponse();
    const detail = heldResponse();
    let accessStatus: 403 | 503 | undefined = 503;
    let accessReads = 0;
    await page.route('**/api/v1/resource-access/sandbox/sbx_route', async (route) => {
      accessReads += 1;
      await initial.ready;
      if (accessStatus === undefined) return route.fallback();
      activity.expectFailure(route, accessStatus);
      await route.fulfill({ status: accessStatus, json: { detail: 'Private upstream details' } });
    });
    await page.route('**/api/v1/sandboxes/sbx_route', async (route) => {
      await detail.ready;
      await route.fallback();
    });

    try {
      await page.goto('/sandboxes/sbx_route');
      const heading = page.locator('.sandbox-page .page-header h1');
      const pause = page.getByRole('button', { name: 'Pause', exact: true });
      await expect(heading).toHaveText('Opening Sandbox');
      await watchLandmarks(page, ['.sandbox-page .page-header', '.sidebar__navigation']);
      await wait(250);
      initial.release();
      const retry = page.getByRole('button', { name: 'Retry environment check' });
      await expect(retry).toBeEnabled();
      await expect(heading).toHaveText('Sandbox unavailable');
      await expect(pause).toHaveCount(0);
      accessStatus = undefined;
      const detailStarted = page.waitForRequest(
        (request) => new URL(request.url()).pathname === '/api/v1/sandboxes/sbx_route',
      );
      const retryBounds = await retry.boundingBox();
      await retry.focus();
      await retry.press('Enter');
      await detailStarted;
      await expect(heading).toHaveText('Opening Sandbox');
      await expect(retry).toBeDisabled();
      await expect(retry).toHaveAttribute('aria-busy', 'true');
      await expect(retry).toBeFocused();
      expect(await retry.boundingBox()).toEqual(retryBounds);
      const readsWhileHeld = accessReads;
      await retry.press('Space');
      await wait(100);
      expect(accessReads).toBe(readsWhileHeld);
      await expect(pause).toHaveCount(0);
      detail.release();
      await expect(heading).toHaveText(fixture.boundary.sandbox.name);
      await expect(pause).toBeEnabled();

      accessStatus = 403;
      // A focus event during a fresh proof need not start another read.
      await expect(heading).toHaveText('Sandbox unavailable', { timeout: 60_000 });
      await expect(pause).toHaveCount(0);
      await expect(page.getByText('Private upstream details')).toHaveCount(0);
      await wait(250);
      const sandbox = await layoutResult(page);
      expect(Math.max(...Object.values(sandbox.drift))).toBeLessThanOrEqual(1);
    } finally {
      initial.release();
      detail.release();
      await close();
    }
  });

  test('returns to the Sandbox through sign-in after a resource 401', async ({ page, baseURL }) => {
    const { fixture, close, activity } = await routeSettledConversation(page, baseURL!);
    const sandboxPath = '/sandboxes/sbx_route';
    const access = heldResponse();
    let signedInAgain = false;
    let returnTo: string | null = null;
    await page.route('**/auth/login?*', async (route) => {
      returnTo = new URL(route.request().url()).searchParams.get('return_to');
      signedInAgain = true;
      activity.expectSignInCancellation();
      await route.fulfill({ status: 302, headers: { location: sandboxPath } });
    });
    await page.route('**/api/v1/resource-access/sandbox/sbx_route', async (route) => {
      if (!signedInAgain) {
        activity.expectFailure(route, 401);
        return route.fulfill({ status: 401, json: { detail: 'Private upstream details' } });
      }
      await access.ready;
      await route.fallback();
    });
    try {
      await page.goto(sandboxPath);
      const heading = page.locator('.sandbox-page .page-header h1');
      const pause = page.getByRole('button', { name: 'Pause', exact: true });
      await expect(heading).toHaveText('Sign in required');
      await expect(pause).toHaveCount(0);
      await expect(page.getByText('Private upstream details')).toHaveCount(0);
      await page.getByRole('button', { name: 'Sign in', exact: true }).click();
      await expect(heading).toHaveText('Opening Sandbox');
      activity.setPhase('startup');
      expect(returnTo).toBe(sandboxPath);
      await expect(pause).toHaveCount(0);
      access.release();
      await expect(heading).toHaveText(fixture.boundary.sandbox.name);
      await expect(pause).toBeEnabled();
    } finally {
      access.release();
      await close();
    }
  });

  test('keeps the mobile conversation fixed when its Sandbox status settles', async ({
    page,
    baseURL,
  }, info) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.emulateMedia({ colorScheme: 'dark', reducedMotion: 'reduce' });
    await page.addInitScript(() => localStorage.setItem('cma:appearance', 'dark'));
    await recordLayout(page);
    const { close } = await routeSettledConversation(page, baseURL!);
    const detail = heldResponse();
    await page.route('**/api/v1/sandboxes/sbx_route', async (route) => {
      await detail.ready;
      await route.fallback();
    });
    try {
      await page.goto(agentPath);
      await expect(page.getByRole('link', { name: 'Sandbox', exact: true })).toBeVisible();
      await expect(page.getByRole('textbox', { name: 'Message' })).toHaveAccessibleDescription(
        'Checking Sandbox status.',
      );
      await page.getByRole('button', { name: 'Show navigation' }).click();
      await expect(page.locator('.sidebar__navigation')).toBeVisible();
      await watchLandmarks(page, ['.agent-toolbar', '.agent-surface__conversation']);
      // The input exclusion window must elapse before the background response settles.
      await wait(550);
      detail.release();
      await expect(page.locator('a.agent-toolbar__pill')).toHaveText('Sandbox · Running');
      await page.evaluate(() => new Promise(requestAnimationFrame));
      await page.evaluate(() => new Promise(requestAnimationFrame));
      const measured = await layoutResult(page);
      const measurements = info.outputPath('sandbox-settlement.json');
      await mkdir(dirname(measurements), { recursive: true });
      await writeFile(measurements, JSON.stringify(measured, null, 2));
      await info.attach('mobile-sandbox-settlement', {
        path: measurements,
        contentType: 'application/json',
      });
      expect(measured.cls).toBeLessThanOrEqual(0.01);
      expect(Math.max(...Object.values(measured.drift))).toBeLessThanOrEqual(1);
    } finally {
      detail.release();
      await close();
    }
  });

  for (const viewport of visualViewports) {
    for (const theme of themes) {
      test(`records stable landmarks at ${viewport.width}×${viewport.height} in ${theme}`, async ({
        browser,
        baseURL,
      }, info) => {
        const mobile = viewport.width === 390;
        const context = await browser.newContext({
          baseURL,
          viewport,
          colorScheme: theme,
          reducedMotion: 'reduce',
          recordVideo: { dir: info.outputPath('video'), size: viewport },
        });
        const page = await context.newPage();
        const video = page.video();
        await page.addInitScript((next) => localStorage.setItem('cma:appearance', next), theme);
        await recordLayout(page);
        const { fixture, close, activity } = await routeSettledConversation(page, baseURL!);
        const { ready: scopeReady, release: resumeScope } = heldResponse();
        const { ready: connectionReady, release: resumeConnection } = heldResponse();
        const { ready: accessReady, release: resumeAccess } = heldResponse();
        let holdConnection = false;
        fixture.boundary.agent = {
          ...fixture.boundary.agent,
          sandbox: { ...fixture.boundary.agent.sandbox, status: 'retired' },
        };
        await page.route('**/api/v1/resource-access/agent/agt_contract', async (route) => {
          await scopeReady;
          await route.fallback();
        });
        await page.route('**/api/v1/sandboxes/sbx_route', async (route) => {
          await wait(600);
          await route.fallback();
        });
        await page.route('**/auth/connections/check', async (route) => {
          if (holdConnection) await connectionReady;
          await route.fulfill({
            json: {
              ready: true,
              checked_at: new Date().toISOString(),
              owner: fixture.owner,
              services: [
                {
                  service: 'cma:codex-subscription',
                  display_name: 'ChatGPT',
                  kind: 'codex',
                  state: 'satisfied',
                  connection_mode: 'hosted',
                },
              ],
            },
          });
        });
        await page.route('**/api/v1/resource-access/sandbox/sbx_route', async (route) => {
          await accessReady;
          await route.fallback();
        });
        const started = performance.now();
        try {
          await page.goto(agentPath);
          await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
          if (mobile) await page.getByRole('button', { name: 'Show navigation' }).click();
          const newAgent = page.getByRole('button', { name: 'New agent', exact: true });
          await expect(newAgent).toHaveAttribute('aria-busy', 'true');
          await expect(newAgent).toBeDisabled();
          await expect(page.locator('.sidebar__navigation')).toBeVisible();
          await watchLandmarks(page, [
            '.sidebar__navigation',
            '.sidebar__agent-button',
            ...(mobile ? ['.frame__menu', 'main.console__surface'] : []),
          ]);
          await wait(500);
          resumeScope();
          await expect(newAgent).toBeEnabled();
          await expect(newAgent).not.toHaveAttribute('aria-busy', 'true');
          const sidebar = await layoutResult(page);
          if (mobile) await page.getByRole('button', { name: 'Hide navigation' }).click();
          const composer = page.getByRole('textbox', { name: 'Message', exact: true });
          await expect(composer).toBeEnabled();
          await expect(page.getByRole('link', { name: 'Sandbox · Running' })).toBeVisible();
          await watchLandmarks(page, [
            mobile ? '.frame__topbar' : '.sidebar__navigation',
            '.agent-composer',
          ]);
          const more = page.getByRole('button', { name: 'More Agent actions', exact: true });
          await more.click();
          holdConnection = true;
          await page
            .getByText('Sign in to your ChatGPT subscription again', { exact: true })
            .click();
          const dialog = page.getByRole('dialog', { name: 'Connect your accounts' });
          await expect(dialog).toBeVisible();
          await expect(dialog.getByRole('button', { name: 'Close', exact: true })).toBeFocused();
          const conversation = await layoutResult(page);
          await watchLandmarks(page, ['[role="dialog"][aria-label="Connect your accounts"]']);
          const before = await dialog.boundingBox();
          await wait(800);
          resumeConnection();
          await expect(
            dialog.getByRole('button', { name: 'Sign in to your ChatGPT subscription again' }),
          ).toBeEnabled();
          const after = await dialog.boundingBox();
          expect(after).toEqual(before);
          const connection = await layoutResult(page);
          await dialog.getByRole('button', { name: 'Close', exact: true }).click();
          await expect(dialog).toBeHidden();
          activity.expectCancellation('sandbox-navigation');
          await page.getByRole('link', { name: /^Sandbox(?: ·|$)/ }).click();
          const checking = page.getByRole('heading', { name: 'Opening Sandbox', exact: true });
          await expect(checking).toBeVisible();
          await expect(page.getByRole('button', { name: 'Check Sandbox access' })).toBeDisabled();
          await watchLandmarks(page, [
            '.sandbox-page .page-header',
            mobile ? '.frame__topbar' : '.sidebar__navigation',
          ]);
          await wait(600);
          resumeAccess();
          await expect(
            page.getByRole('heading', { name: fixture.boundary.sandbox.name, exact: true }),
          ).toBeVisible();
          await wait(500);
          const sandbox = await layoutResult(page);
          const measurements = info.outputPath('layout-measurements.json');
          await mkdir(dirname(measurements), { recursive: true });
          await writeFile(
            measurements,
            JSON.stringify(
              {
                viewport,
                theme,
                sidebar,
                conversation,
                connection,
                sandbox,
                dialog: { before, after },
              },
              null,
              2,
            ),
          );
          await info.attach('layout-measurements', {
            path: measurements,
            contentType: 'application/json',
          });
          for (const [surface, measured] of Object.entries({
            sidebar,
            conversation,
            connection,
            sandbox,
          })) {
            expect(measured.cls, surface).toBeLessThanOrEqual(0.01);
            expect(Math.max(...Object.values(measured.drift)), surface).toBeLessThanOrEqual(1);
            expect(measured.falseTerminal, surface).toEqual([]);
          }
          await wait(Math.max(0, 15_000 - (performance.now() - started)));
        } finally {
          resumeScope();
          resumeAccess();
          resumeConnection();
          try {
            await close();
          } finally {
            await context.close();
          }
        }
        await info.attach('recording', { path: await video!.path(), contentType: 'video/webm' });
      });
    }
  }
});

for (const viewport of visualViewports) {
  const { width } = viewport;
  for (const theme of themes) {
    test(`captures the affected surfaces at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      await page.setViewportSize(viewport);
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((next) => localStorage.setItem('cma:appearance', next), theme);
      const { fixture, close, activity } = await routeSettledConversation(page, baseURL!);
      try {
        await page.goto(agentPath);
        await expect(page.getByText(settledReply)).toBeVisible();
        await page.screenshot({ path: info.outputPath(`conversation-${width}-${theme}.png`) });
        activity.expectCancellation('sandbox-navigation');
        await page.goto(`/sandboxes/${fixture.boundary.sandbox.id}`);
        await expect(
          page.getByRole('heading', { name: fixture.boundary.sandbox.name, exact: true }),
        ).toBeVisible();
        await page.screenshot({ path: info.outputPath(`sandbox-${width}-${theme}.png`) });
      } finally {
        await close();
      }
    });
  }
}
