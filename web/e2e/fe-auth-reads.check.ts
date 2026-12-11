import { setTimeout as wait } from 'node:timers/promises';
import { mkdir, writeFile } from 'node:fs/promises';
import { dirname } from 'node:path';
import { expect, test } from '@playwright/test';
import {
  agentPath,
  emulateHidden,
  layoutResult,
  recordLayout,
  recordReadActivity,
  recurringBudget,
  routeSettledConversation,
  settledReply,
  watchLandmarks,
} from './fe-auth-reads.fixture';

const idleWindowMs = 600_000;
const hiddenWindowMs = 65_000;
const agentV2Path = '/api/v2/agents/agt_contract';
const conversationStream = `${agentV2Path}/events`;
const accountPath = '/auth/session';
const visualViewports = [
  { width: 1440, height: 900 },
  { width: 390, height: 844 },
] as const;
const themes = ['light', 'dark'] as const;

function heldResponse() {
  let release!: () => void;
  const ready = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { ready, release };
}

test('keeps the visible and hidden idle conversation within the read budget', async ({
  page,
  baseURL,
}, testInfo) => {
  const sourceSha = process.env.FE_1C_SOURCE_SHA;
  const mode = process.env.FE_1C_MEASUREMENT_MODE ?? 'candidate';
  if (!sourceSha || !/^[a-f0-9]{40}$/.test(sourceSha))
    throw new Error('FE_1C_SOURCE_SHA must identify the preview build.');
  if (mode !== 'baseline' && mode !== 'candidate')
    throw new Error('FE_1C_MEASUREMENT_MODE must be baseline or candidate.');
  const build = await page.request.get('/build-info.json');
  await expect(build).toBeOK();
  expect(await build.json()).toMatchObject({ revision: sourceSha });
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('Emulation.setFocusEmulationEnabled', { enabled: true });
  const { fixture, close } = await routeSettledConversation(page, baseURL!);
  const activity = recordReadActivity(page);
  const foregroundAccount = heldResponse();
  const visibility: { at: number; state: string }[] = [];
  const sampleVisibility = async () =>
    visibility.push({
      at: performance.now(),
      state: await page.evaluate(() => document.visibilityState),
    });
  try {
    await page.goto(agentPath);
    await expect(page.getByText(settledReply)).toBeVisible();
    await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toBeEnabled();
    await expect.poll(() => fixture.streams.size).toBe(1);
    await sampleVisibility();
    expect(visibility[0]?.state).toBe('visible');
    await wait(1500);
    const start = performance.now();
    await wait(idleWindowMs);
    const idle = activity.between(start, start + idleWindowMs);
    await sampleVisibility();
    const hiddenStart = performance.now();
    await emulateHidden(page, true);
    await sampleVisibility();
    expect(visibility.at(-1)?.state).toBe('hidden');
    await wait(Math.max(0, hiddenStart + hiddenWindowMs - performance.now()));
    const hiddenStreamCount = fixture.streams.size;
    const hidden = activity.between(hiddenStart, hiddenStart + hiddenWindowMs);
    if (mode === 'candidate') {
      await page.route(`**${accountPath}`, async (route) => {
        await foregroundAccount.ready;
        await route.fallback();
      });
    }
    const returnedAt = performance.now();
    await emulateHidden(page, false);
    await sampleVisibility();
    expect(visibility.at(-1)?.state).toBe('visible');
    if (mode === 'candidate') {
      await expect
        .poll(() => activity.between(returnedAt, performance.now()).totalByEndpoint[accountPath])
        .toBe(1);
      await wait(250);
      expect(fixture.streams.size).toBe(0);
      foregroundAccount.release();
    }
    await expect.poll(() => fixture.streams.size).toBe(1);
    await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toBeEnabled();
    await wait(1500);
    const returnActivity = activity.between(returnedAt, performance.now());
    const counts = testInfo.outputPath('read-counts.json');
    await mkdir(dirname(counts), { recursive: true });
    await writeFile(
      counts,
      JSON.stringify(
        {
          sourceSha,
          mode,
          idle,
          hidden,
          hiddenStreamCount,
          returnActivity,
          visibility,
          browserErrors: activity.browserErrors,
        },
        null,
        2,
      ) + '\n',
    );
    await testInfo.attach('read-counts', { contentType: 'application/json', path: counts });
    expect(fixture.boundary.errors).toEqual([]);
    expect(fixture.errors).toEqual([]);
    if (mode === 'candidate') {
      expect(idle.starts).toBeLessThanOrEqual(60);
      expect(Object.keys(idle.totalByEndpoint).sort()).toEqual(Object.keys(recurringBudget).sort());
      for (const [endpoint, count] of Object.entries(idle.totalByEndpoint))
        expect(count, endpoint).toBeLessThanOrEqual(recurringBudget[endpoint]!);
      expect(hidden.starts).toBe(0);
      expect(hiddenStreamCount).toBe(0);
      expect(returnActivity.totalByEndpoint[accountPath]).toBe(1);
      expect(returnActivity.totalByEndpoint[conversationStream]).toBe(1);
      const resumed = fixture.reads
        .filter((path) => path.startsWith(`${conversationStream}?`))
        .at(-1);
      expect(new URLSearchParams(resumed?.split('?')[1]).get('after_cursor')).toBe(
        fixture.items.at(-1)?.cursor,
      );
      for (const endpoint of ['events/head', 'events/snapshot', 'command-reviews', 'queued-inputs'])
        expect(returnActivity.totalByEndpoint[`${agentV2Path}/${endpoint}`]).toBeUndefined();
    }
  } catch (error) {
    await testInfo.attach('read-check-diagnostic', {
      contentType: 'application/json',
      body: JSON.stringify({
        requests: activity.between(0, performance.now()),
        browserErrors: activity.browserErrors,
        fixtureErrors: fixture.errors,
        unsupportedPaths: fixture.boundary.unexpected,
      }),
    });
    await testInfo.attach('conversation-at-failure', {
      contentType: 'image/png',
      body: await page.screenshot(),
    });
    throw error;
  } finally {
    foregroundAccount.release();
    await close();
  }
});

test.describe('layout and false-status regressions', () => {
  test('keeps conversation landmarks fixed when raw history export fails', async ({
    page,
    baseURL,
  }, info) => {
    await recordLayout(page);
    const { close } = await routeSettledConversation(page, baseURL!);
    const { ready, release } = heldResponse();
    await page.route('**/api/v1/agents/agt_contract/history', async (route) => {
      await ready;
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
    const { close } = await routeSettledConversation(page, baseURL!);
    const { ready, release } = heldResponse();
    await page.route('**/api/v1/resource-access/agent/agt_contract', async (route) => {
      await ready;
      await route.fulfill({ status: 403, json: { detail: 'Private upstream details' } });
    });
    try {
      await page.goto(agentPath);
      const create = page.getByRole('button', { name: 'New agent', exact: true });
      await expect(create).toHaveAttribute('aria-busy', 'true');
      await watchLandmarks(page, ['.sidebar__navigation', '.sidebar__new']);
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
    const { fixture, close } = await routeSettledConversation(page, baseURL!);
    const initial = heldResponse();
    const detail = heldResponse();
    let accessStatus: 403 | 503 | undefined = 503;
    let accessReads = 0;
    await page.route('**/api/v1/resource-access/sandbox/sbx_route', async (route) => {
      accessReads += 1;
      await initial.ready;
      if (accessStatus === undefined) return route.fallback();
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
    const { fixture, close } = await routeSettledConversation(page, baseURL!);
    const sandboxPath = '/sandboxes/sbx_route';
    const access = heldResponse();
    let signedInAgain = false;
    let returnTo: string | null = null;
    await page.route('**/auth/login?*', async (route) => {
      returnTo = new URL(route.request().url()).searchParams.get('return_to');
      signedInAgain = true;
      await route.fulfill({ status: 302, headers: { location: sandboxPath } });
    });
    await page.route('**/api/v1/resource-access/sandbox/sbx_route', async (route) => {
      if (!signedInAgain)
        return route.fulfill({ status: 401, json: { detail: 'Private upstream details' } });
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
        const { fixture, close } = await routeSettledConversation(page, baseURL!);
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
            '.sidebar__new',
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
        } catch (error) {
          await page.screenshot({ path: info.outputPath('layout-at-failure.png') });
          throw error;
        } finally {
          resumeScope();
          resumeAccess();
          resumeConnection();
          await close();
          await context.close();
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
      const { fixture, close } = await routeSettledConversation(page, baseURL!);
      try {
        await page.goto(agentPath);
        await expect(page.getByText(settledReply)).toBeVisible();
        await page.screenshot({ path: info.outputPath(`conversation-${width}-${theme}.png`) });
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
