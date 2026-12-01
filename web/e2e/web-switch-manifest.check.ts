import { expect } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { operationsAccessibilityTest as test } from './operations-a11y-matrix';
import type { WebSwitchManifest } from '../src/shell/switchManifest';

test('Reports compiled switch evidence and restores the exact account focus', async ({
  page,
  baseURL,
}) => {
  const fixture = new LocalStartup();
  await fixture.route(page, baseURL!);
  const evidence = await page.request.get('/switch-manifest.json');
  expect(evidence.ok()).toBe(true);
  const compiled: WebSwitchManifest = await evidence.json();
  expect(compiled.digest).toMatch(/^[0-9a-f]{64}$/);
  expect(compiled.switches).toEqual(
    expect.arrayContaining([
      expect.objectContaining({
        key: 'VITE_WEB_SWITCH_MANIFEST_ENABLED',
        effective: true,
        source: 'process',
        input: true,
      }),
      expect.objectContaining({
        key: 'VITE_SAVED_DOCUMENT_EXPORT_ENABLED',
        effective: true,
        source: 'process',
        input: true,
      }),
      expect.objectContaining({
        key: 'VITE_DENIED_AGENT_HOME_ENABLED',
        effective: false,
        source: 'process',
        input: false,
      }),
    ]),
  );
  let manifestRequests = 0;
  await page.route('**/switch-manifest.json', (route) => {
    manifestRequests += 1;
    return route.abort();
  });
  await page.goto('/agents/agt_contract');
  // Wait for initial conversation focus before driving the account menu.
  await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toBeFocused();
  const mobile = page.viewportSize()!.width === 390;
  const navigation = page.getByRole('button', { name: 'Show navigation', exact: true });
  if (mobile) await navigation.click();
  const account = page.getByRole('button', { name: /Account menu for/ });
  await account.press('Enter');
  await page.getByRole('menuitem', { name: 'Web build switches', exact: true }).press('Enter');
  const dialog = page.getByRole('dialog', { name: 'Web build switches' });
  const close = dialog.getByRole('button', { name: 'Close', exact: true });
  await expect(close).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(close).toBeFocused();
  await expect(dialog.getByText(compiled.digest, { exact: true })).toBeVisible();
  await expect(
    dialog.getByText(compiled.build.revision || 'Unavailable for this local build', {
      exact: true,
    }),
  ).toBeVisible();
  for (const entry of compiled.switches) {
    const row = dialog
      .getByRole('listitem')
      .filter({ has: page.getByText(entry.key, { exact: true }) });
    const input =
      entry.source === 'default'
        ? 'Unset'
        : `${entry.input === 'invalid' ? 'Invalid input' : entry.input} (${entry.source === 'process' ? 'Build environment' : 'Vite env file'})`;
    await expect(row.getByRole('definition')).toHaveText([
      input,
      String(entry.default),
      String(entry.effective),
    ]);
  }
  expect(await dialog.evaluate((element) => element.scrollWidth <= element.clientWidth)).toBe(true);
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
  await expect(account).toBeFocused();
  if (mobile) {
    await page.keyboard.press('Escape');
    await expect(navigation).toBeFocused();
  }
  expect(manifestRequests).toBe(0);
  expect(fixture.writes).toEqual([]);
});
