import { test, expect } from '@playwright/test';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { LocalStartup, localTime } from './agent-startup-fixtures';
import { desktopBoundary } from './desktop-rfb.fixture';

test('LOCAL browser UI decodes bounded images, defaults selection, expires Live and preserves the conversation', async ({
  page,
  baseURL,
}, info) => {
  const proof = process.env.CMA_BROWSER_PROOF_DIRECTORY;
  const images = proof
    ? [0, 1].map((index) =>
        readFileSync(join(proof, `native-page-${index}.jpg`)).toString('base64'),
      )
    : await page.evaluate(() => {
        // Use actual JPEGs so the fixture exercises image decoding and frame replacement.
        const canvas = document.createElement('canvas');
        canvas.width = 1280;
        canvas.height = 720;
        const context = canvas.getContext('2d');
        if (!context) throw new Error('Could not create the browser frame fixture');
        return ['#264f78', '#8c451c'].map((color) => {
          context.fillStyle = color;
          context.fillRect(0, 0, canvas.width, canvas.height);
          return canvas.toDataURL('image/jpeg').slice('data:image/jpeg;base64,'.length);
        });
      });
  const boundary = new LocalStartup();
  boundary.agent = { ...boundary.agent, desktop: true };
  boundary.events = [
    {
      seq: 1,
      appended_at: localTime,
      kind: {
        type: 'tool_call_started',
        call_id: 'browser-command',
        title: 'cma-browser navigate',
        kind: 'execute',
        status: 'completed',
      },
    },
  ];
  await boundary.route(page, baseURL!);
  await desktopBoundary(page);
  const feature = (state: string) => ({
    state,
    reason: 'controlled_U_protocol',
    scope: 'agent_browser',
    writable: false,
  });
  await page.route(
    (url) => url.pathname === '/api/v1/agents/agt_contract/environment',
    (route) =>
      route.fulfill({
        json: {
          agent_id: 'agt_contract',
          policy_revision: 1,
          runtime_incarnation: 'ui-proof',
          revalidate_at: null,
          files: feature('available'),
          operation_output: feature('available'),
          browser: feature('available'),
          replay: feature('unsupported'),
          control: feature('unsupported'),
        },
      }),
  );
  let current = 0;
  let sequence = 0;
  let disconnected = false;
  let reads = 0;
  let releases = 0;
  await page.route('**/api/v1/agents/agt_contract/browser?*', (route) => {
    if (route.request().method() === 'DELETE') releases += 1;
    else reads += 1;
    if (disconnected && route.request().method() === 'GET') return route.abort();
    return route.fulfill({
      json: {
        agent_id: 'agt_contract',
        runtime_incarnation: 'ui-proof',
        context_id: 'e9ed9ab9-02a9-4c1e-91f5-7e13ca191b24',
        state: 'live',
        location: 'Local page',
        observers: 1,
        captures: sequence,
        bytes: 20000,
        min_interval_ms: 1000,
        fresh_for_ms: 3000,
        max_frame_bytes: 262144,
        max_observers: 16,
        frame: {
          sequence: ++sequence,
          captured_at: new Date().toISOString(),
          media_type: 'image/jpeg',
          width: 1280,
          height: 720,
          data: images[current],
        },
      },
    });
  });
  await page.setViewportSize({ width: 1440, height: 1000 });
  await page.goto('/agents/agt_contract');
  await page.getByRole('textbox', { name: 'Message' }).fill('Keep this conversation draft');
  const openComputer = page.getByRole('button', { name: 'Show Agent computer' });
  if (await openComputer.isVisible()) await openComputer.click();
  await expect(page.getByRole('tab', { name: 'Screen', exact: true })).toHaveAttribute(
    'aria-selected',
    'true',
  );
  const observation = page.getByRole('region', { name: 'Browser observation' });
  const live = observation.getByRole('figure', { name: 'Live browser page' });
  const reconnectAnnouncements = page
    .locator('[data-live-announcer] [aria-live="polite"]')
    .getByText('Last frame · Reconnecting…', { exact: true });
  await expect(live).toBeVisible();
  const image = observation.getByAltText('Agent browser page');
  await expect(image).toHaveJSProperty('naturalWidth', 1280);
  await expect(image).toHaveAttribute('src', `data:image/jpeg;base64,${images[0]}`);
  current = 1;
  await expect(image).toHaveAttribute('src', `data:image/jpeg;base64,${images[1]}`);
  await expect(reconnectAnnouncements).toHaveCount(0);
  for (const width of [1440, 390, 320]) {
    await page.setViewportSize({ width, height: 1000 });
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1)).toBe(
      true,
    );
    await expect(image).toBeVisible();
    await expect
      .poll(() =>
        image.evaluate((element) => {
          const bounds = element.getBoundingClientRect();
          return (
            bounds.left >= 0 &&
            bounds.right <= innerWidth &&
            bounds.top >= 0 &&
            bounds.bottom <= innerHeight
          );
        }),
      )
      .toBe(true);
    await page.screenshot({ path: info.outputPath(`browser-${width}.png`), fullPage: true });
  }
  disconnected = true;
  await expect(live).not.toBeVisible({ timeout: 5000 });
  await expect(observation.getByText('Last frame · Reconnecting…', { exact: true })).toBeVisible();
  await expect(reconnectAnnouncements).toHaveCount(1);
  await page.getByRole('button', { name: 'Close computer' }).click();
  await expect(page.getByRole('textbox', { name: 'Message' })).toHaveValue(
    'Keep this conversation draft',
  );
  await expect.poll(() => releases).toBeGreaterThan(0);
  const closed = reads;
  await page.waitForTimeout(1500);
  expect(reads).toBe(closed);
  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});
