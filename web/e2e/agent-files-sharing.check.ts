import { test, expect, type Locator, type Page, type TestInfo } from '@playwright/test';
import { registerComputerFilesSelectionCases } from './agent-files-selection.cases';
import { files, longName } from './agent-files-sharing.fixture';
import type { AgentShareLink } from '../src/api-client/index';
import { LocalStartup, localTime } from './agent-startup-fixtures';

// Public HTTP fixtures exercise the full browser UI, not a running Sandbox/backend.
const longAgentTitle = 'ReviewTheCompleteResearchEvidenceBeforePublishingTheFinalReport';
async function narrowHeader(page: Page, title: string, owner: boolean) {
  const header = page.locator('.agent-toolbar');
  const heading = header.getByRole('heading', { name: title, exact: true });
  const more = header.getByRole('button', { name: 'More Agent actions' });
  const actions = [
    header.getByRole('button', { name: 'Show Agent files' }),
    header.getByRole('button', { name: 'Show Agent computer' }),
    more,
  ];
  const share = header.getByRole('button', { name: 'Share', exact: true });
  if (owner) actions.splice(2, 0, share);
  else await expect(share).toHaveCount(0);
  const widths = [479, 480, 481, 500, 520, 390, 320].map((width) => ({
    width,
    conversationWidth: width,
  }));
  if (owner) widths.unshift({ width: 784, conversationWidth: 512 });
  for (const { width, conversationWidth } of widths) {
    await page.setViewportSize({ width, height: 844 });
    await expect
      .poll(() => header.evaluate((element) => element.clientWidth))
      .toBe(conversationWidth);
    if (width !== conversationWidth)
      await expect(page.getByRole('button', { name: 'Hide navigation' })).toBeVisible();
    await expect(header).toBeInViewport({ ratio: 1 });
    const titleText = heading.locator('.agent-toolbar__title');
    expect((await titleText.boundingBox())!.height).toBeLessThanOrEqual(40);
    expect(
      (await titleText.boundingBox())!.width,
      `title text in the ${conversationWidth}px conversation`,
    ).toBeGreaterThanOrEqual(96);
    const poster = header.locator('.agent-mascot__poster');
    await expect(poster).toHaveCSS('width', '32px');
    await expect(poster).toHaveCSS('height', '32px');
    await expect.poll(() => poster.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBe(32);
    await expect(header.locator('.agent-mascot__sprite')).toHaveCount(0);
    for (const action of actions) {
      await expect(action).toBeInViewport({ ratio: 1 });
      const box = (await action.boundingBox())!;
      expect(box.height).toBeGreaterThanOrEqual(44);
      expect(box.width).toBeGreaterThanOrEqual(44);
    }
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(width);
  }
  await actions[0]!.focus();
  for (const action of actions.slice(1)) {
    await page.keyboard.press('Tab');
    await expect(action).toBeFocused();
  }
  await page.keyboard.press('Enter');
  const menu = page.getByRole('menu', { name: 'More Agent actions' });
  await expect(menu).toBeVisible();
  if (!owner) await expect(menu.getByRole('menuitem', { name: /^Rename/ })).toBeDisabled();
  await page.keyboard.press('Escape');
  await expect(more).toBeFocused();
  await page.setViewportSize({ width: 1440, height: 1000 });
}

async function screenshots(page: Page, dialog: Locator, name: string, info: TestInfo) {
  for (const theme of ['light', 'dark']) {
    await page.evaluate((value) => {
      document.body.toggleAttribute('data-ds-dark-theme', value === 'dark');
      document.documentElement.style.colorScheme = value;
    }, theme);
    for (const width of [1440, 390, 320]) {
      await page.setViewportSize({ width, height: 1000 });
      await expect(dialog).toBeVisible();
      await expect
        .poll(() =>
          dialog.evaluate((element) => {
            const box = element.getBoundingClientRect();
            return (
              box.left >= 0 &&
              box.right <= innerWidth + 1 &&
              box.top >= 0 &&
              box.bottom <= innerHeight + 1 &&
              element.scrollWidth <= element.clientWidth + 1
            );
          }),
        )
        .toBe(true);
      await expect
        .poll(() => page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1))
        .toBe(true);
      await page.screenshot({
        path: info.outputPath(`${name}-${theme}-${width}.png`),
        fullPage: true,
        animations: 'disabled',
      });
      const lowerContent =
        name === 'share-links' ? dialog.getByRole('article').last() : dialog.getByRole('textbox');
      await lowerContent.scrollIntoViewIfNeeded();
      await expect(lowerContent).toBeVisible();
      await expect
        .poll(() =>
          lowerContent.evaluate((element) => {
            const box = element.getBoundingClientRect();
            return (
              box.left >= 0 &&
              box.right <= innerWidth + 1 &&
              element.scrollWidth <= element.clientWidth + 1
            );
          }),
        )
        .toBe(true);
      await page.screenshot({
        path: info.outputPath(`${name}-content-${theme}-${width}.png`),
        fullPage: true,
        animations: 'disabled',
      });
    }
  }
  await page.setViewportSize({ width: 1440, height: 1000 });
}

test('LOCAL owner files and independent share links fit desktop and narrow screens', async ({
  page,
  baseURL,
}, info) => {
  const boundary = new LocalStartup();
  boundary.sandbox = {
    ...boundary.sandbox,
    runtime_version: 'runtime-fixture',
    lifecycle: { pause: { allowed: true }, revive: { allowed: false } },
  };
  const ownerTitle = `${longAgentTitle} — results, decisions and follow-up from the review`;
  boundary.agent = { ...boundary.agent, owner_title: ownerTitle };
  await boundary.route(page, baseURL!);
  const filesystem = await files(page);
  let links: AgentShareLink[] = [];
  const commands: { method: string; key?: string }[] = [];
  await page.route('**/api/v1/organizations', (route) =>
    route.fulfill({
      json: { items: [{ id: 'research', role: 'member', display_name: 'Research team' }] },
    }),
  );
  await page.route('**/api/v1/agents/agt_contract/share-links**', async (route) => {
    const request = route.request();
    if (request.method() === 'GET') return route.fulfill({ json: { items: links } });
    commands.push({ method: request.method(), key: request.headers()['idempotency-key'] });
    if (request.method() === 'POST') {
      const body = request.postDataJSON();
      expect(body.token).toMatch(/^[a-f0-9]{64}$/);
      const link: AgentShareLink = {
        id: `share-${links.length + 1}`,
        agent_id: 'agt_contract',
        audience: body.audience,
        mode: body.mode,
        shared_by: { subject: 'local-owner', display_name: 'Alex Chen', avatar_url: null },
        created_at: localTime,
        revoked_at: null,
        revision: 1,
        accepted_count: 0,
      };
      links.push(link);
      return route.fulfill({ json: link });
    }
    const url = new URL(request.url());
    const link = links.find((item) => url.pathname.endsWith(`/${item.id}`))!;
    expect(url.searchParams.get('expected_revision')).toBe(String(link.revision));
    links = links.filter((item) => item.id !== link.id);
    return route.fulfill({ json: { ...link, revision: 2, revoked_at: localTime } });
  });
  await page.setViewportSize({ width: 1440, height: 1000 });
  await page.goto('/agents/agt_contract');
  await narrowHeader(page, ownerTitle, true);
  const composer = page.getByRole('textbox', { name: 'Message', exact: true });
  await composer.fill('Preserve my unsent message while browsing files.');
  await page.getByRole('button', { name: 'Show Agent files' }).click();
  const fileDialog = page.getByRole('complementary', { name: 'Agent computer' });
  await fileDialog.getByRole('button', { name: 'Sandbox root /home/', exact: true }).click();
  await expect(fileDialog.getByRole('button', { name: '.dockerignore', exact: true })).toHaveCount(
    0,
  );
  await fileDialog.getByRole('checkbox', { name: 'Show hidden' }).check();
  await fileDialog.getByRole('button', { name: '.dockerignore', exact: true }).click();
  await fileDialog
    .getByRole('textbox', { name: 'Contents of .dockerignore' })
    .fill('node_modules\ntarget\n.cache\n');
  await fileDialog.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(fileDialog.getByText('File saved.')).toBeVisible();
  expect(filesystem.contents.get('.dockerignore')).toBe('node_modules\ntarget\n.cache\n');
  await fileDialog.getByRole('button', { name: longName, exact: true }).click();
  await expect(fileDialog.getByRole('textbox', { name: `Contents of ${longName}` })).toContainText(
    'A deliberately long filename',
  );
  await screenshots(page, fileDialog, 'files', info);
  expect(
    await fileDialog
      .locator('.agent-files__row')
      .evaluateAll((rows) => rows.every((row) => row.getBoundingClientRect().height === 40)),
  ).toBe(true);
  const download = page.waitForEvent('download');
  await fileDialog.getByRole('button', { name: 'Download file' }).click();
  expect((await download).suggestedFilename()).toBe(longName);
  await page.getByRole('button', { name: 'Close computer', exact: true }).click();
  await page.getByRole('button', { name: 'Share', exact: true }).click();
  const shareDialog = page.getByRole('dialog', { name: 'Share Agent session' });
  await shareDialog.getByRole('button', { name: 'Create link' }).click();
  await expect(shareDialog.getByRole('textbox', { name: 'Share link 1 URL' })).toHaveValue(
    /\/agent-manager\/share\/share-1#[a-f0-9]{64}$/,
  );
  await shareDialog.getByRole('button', { name: 'Share audience' }).click();
  await page.getByRole('option', { name: 'Organization members' }).click();
  await shareDialog.getByRole('button', { name: 'Share permission' }).click();
  await page.getByRole('option', { name: 'View and write', exact: true }).click();
  await shareDialog.getByRole('button', { name: 'Create link' }).click();
  await expect(shareDialog.getByRole('textbox', { name: 'Share link 2 URL' })).toBeVisible();
  await screenshots(page, shareDialog, 'share-links', info);
  const firstLink = shareDialog.getByRole('article', { name: 'Share link 1', exact: true });
  await firstLink.getByRole('button', { name: 'Revoke link' }).click();
  await firstLink.getByRole('button', { name: 'Revoke access' }).click();
  await expect(shareDialog.getByRole('article')).toHaveCount(1);
  expect(links.map((link) => link.id)).toEqual(['share-2']);
  await shareDialog.getByRole('button', { name: 'Close', exact: true }).click();
  await expect(composer).toHaveValue('Preserve my unsent message while browsing files.');
  expect(commands).toHaveLength(3);
  expect(commands.every((command) => Boolean(command.key))).toBe(true);
  expect(filesystem.writes).toEqual([{ method: 'POST', path: '.dockerignore' }]);
  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});

test('LOCAL share URL redemption opens an attributed reader with read-only files', async ({
  page,
  baseURL,
}, info) => {
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL!);
  const filesystem = await files(page, false);
  const token = 'ab'.repeat(32);
  const redemption: unknown[] = [];
  const shared = {
    access: 'shared',
    id: 'agt_contract',
    title: longAgentTitle,
    status: 'ready',
    created_at: localTime,
    updated_at: localTime,
  };
  await page.route('**/auth/session', (route) =>
    route.fulfill({
      json: {
        authenticated: true,
        subject: 'local-reader',
        display_name: 'Local reader',
        capabilities: ['use_own_sandboxes'],
      },
    }),
  );
  await page.route('**/api/v1/sandboxes', (route) => route.fulfill({ json: { items: [] } }));
  await page.route('**/api/v1/agents/agt_contract', (route) => route.fulfill({ json: shared }));
  await page.route('**/api/v1/agents/provenance**', (route) =>
    route.fulfill({
      json: {
        items: [
          {
            agent_id: shared.id,
            title: shared.title,
            status: shared.status,
            created_at: localTime,
            updated_at: localTime,
            creation_origin: 'manual',
          },
        ],
      },
    }),
  );
  await page.route('**/api/v1/resource-access/agent/agt_contract', (route) =>
    route.fulfill({
      json: {
        capabilities: ['view_details', 'view_history', 'view_files'],
        policy_revision: 1,
        revalidate_at: null,
        owner: { kind: 'person', is_current_person: false },
        shared_by: { subject: 'local-owner', display_name: 'Alex Chen', avatar_url: null },
      },
    }),
  );
  await page.route('**/api/v1/agent-share-links/shared-link/redeem', (route) => {
    expect(route.request().url()).not.toContain(token);
    redemption.push(route.request().postDataJSON());
    return route.fulfill({
      json: {
        id: 'shared-link',
        agent_id: 'agt_contract',
        audience: { kind: 'public' },
        mode: 'view',
        shared_by: { subject: 'local-owner', display_name: 'Alex Chen', avatar_url: null },
        created_at: localTime,
        revoked_at: null,
        revision: 2,
        accepted_count: 1,
      },
    });
  });
  await page.setViewportSize({ width: 1440, height: 1000 });
  await page.goto(`/agent-manager/share/shared-link#${token}`);
  await expect(page.getByRole('heading', { name: shared.title })).toBeVisible();
  await expect(page.getByRole('note')).toContainText('Shared by Alex Chen');
  await expect(page.getByRole('note')).toContainText('View-only access');
  const status = page.locator('.agent-toolbar__status');
  await expect(status.getByText('Read only', { exact: true })).toBeVisible();
  await expect(status.getByText('Ready', { exact: true })).toBeVisible();
  await narrowHeader(page, shared.title, false);
  expect(new URL(page.url()).hash).toBe('');
  expect(redemption.length).toBeGreaterThan(0);
  expect(redemption.every((body) => JSON.stringify(body) === JSON.stringify({ token }))).toBe(true);
  await expect(page.getByRole('textbox', { name: 'Message', exact: true })).toHaveCount(0);
  await expect(page.getByRole('button', { name: /^Model and reasoning effort:/ })).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Permission mode' })).toHaveCount(0);
  await page.screenshot({
    path: info.outputPath('shared-reader-desktop.png'),
    fullPage: true,
    animations: 'disabled',
  });
  await page.getByRole('button', { name: 'Show Agent files' }).click();
  const dialog = page.getByRole('complementary', { name: 'Agent computer' });
  await dialog.getByRole('checkbox', { name: 'Show hidden' }).check();
  await dialog.getByRole('button', { name: '.dockerignore', exact: true }).click();
  await expect(dialog.getByRole('textbox', { name: 'Contents of .dockerignore' })).toHaveAttribute(
    'readonly',
    '',
  );
  await expect(dialog.getByRole('button', { name: 'Download file' })).toBeEnabled();
  await expect(dialog.getByRole('button', { name: 'Delete file' })).toHaveCount(0);
  await expect(dialog.getByRole('button', { name: 'Upload' })).toHaveCount(0);
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
  await dialog.getByRole('button', { name: 'Copy path', exact: true }).click();
  await expect(dialog.getByText('Path copied.', { exact: true })).toBeVisible();
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe('/home/.dockerignore');
  await screenshots(page, dialog, 'shared-files', info);
  expect(filesystem.writes).toEqual([]);
  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});

test('LOCAL shared composer exposes model and permission controls with operating access', async ({
  page,
  baseURL,
}) => {
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL!);
  await page.route('**/api/v1/agents/agt_contract', (route) =>
    route.fulfill({ json: { ...boundary.agent, access: 'shared' } }),
  );
  await page.route('**/api/v1/agents/provenance?*', (route) =>
    route.fulfill({ json: { items: [] } }),
  );
  await page.route('**/api/v2/agents/agt_contract/events/head', (route) =>
    route.fulfill({
      status: 503,
      json: { code: 'unavailable', detail: 'Optional live head unavailable.' },
    }),
  );
  let operator = true;
  await page.route('**/api/v1/resource-access/agent/agt_contract', (route) =>
    route.fulfill({
      json: {
        capabilities: [
          'view_details',
          'view_history',
          'interact',
          ...(operator ? ['operate_agent'] : []),
        ],
        owner: { kind: 'person', is_current_person: false },
        policy_revision: operator ? 1 : 2,
        revalidate_at: null,
      },
    }),
  );
  await page.goto('/agents/agt_contract');
  const form = page.getByRole('form', { name: 'Message Agent' });
  const chip = form.getByRole('button', { name: /^Model and reasoning effort:/ });
  const permission = form.getByRole('button', { name: 'Permission mode', exact: true });
  await expect(permission).toBeVisible();
  await chip.click();
  const dialog = page.getByRole('dialog', { name: 'Model and reasoning effort' });
  await expect(
    dialog.getByRole('radiogroup', { name: 'Model' }).getByRole('radio', { checked: true }),
  ).toHaveValue('gpt-6');
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveCount(0);
  await expect(chip).toBeFocused();
  operator = false;
  await page.reload();
  await expect(form.getByRole('textbox', { name: 'Message' })).toBeVisible();
  await expect(chip).toHaveCount(0);
  await expect(permission).toHaveCount(0);
  await expect(form.getByRole('button', { name: 'Context usage', exact: true })).toBeVisible();
  await expect(form.getByRole('button', { name: 'Turn token usage', exact: true })).toBeVisible();
  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
  expect(boundary.errors).toEqual([]);
});

registerComputerFilesSelectionCases();
