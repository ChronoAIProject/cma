import {
  channelLifecycleCases,
  registerChannelUpdateRecoveryCases,
} from './channel-lifecycle-cases';
import { test, expect } from '@playwright/test';
import {
  chooseStudioPlatform,
  fillStudioAgent,
  nextStudioStep,
  setup,
} from './channel-setup.fixture';

registerChannelUpdateRecoveryCases();

for (const width of [390, 1440]) {
  test(`LOCAL channel setup at ${width}px exposes required fields and preserves the original create request`, async ({
    page,
    baseURL,
  }, info) => {
    await page.setViewportSize({ width, height: 1000 });
    const writes = await setup(page, baseURL!);
    const platforms = page.getByRole('group', { name: 'Source platform' });
    await expect(platforms.getByRole('radio')).toHaveCount(6);
    await expect(page.getByText('Choose a source to see its connection settings.')).toBeVisible();
    await page.getByLabel('Channel name', { exact: true }).fill('Local review channel');
    await chooseStudioPlatform(page, 'Telegram', 'Relay');
    await page.screenshot({ path: info.outputPath(`channel-connection-${width}.png`) });
    await nextStudioStep(page);
    await expect(page.getByRole('heading', { name: 'Fix these fields to continue' })).toBeFocused();
    await page.getByRole('button', { name: /NyxID issuer: Enter a relay issuer/ }).click();
    const issuer = page.getByLabel('NyxID issuer', { exact: true });
    await expect(issuer).toBeFocused();
    expect(writes).toEqual([]);
    await issuer.fill('https://relay.example.test');
    await page.getByLabel('Signing key ID', { exact: true }).fill('local-signing');
    await page.getByLabel('Route IDs 1', { exact: true }).fill('local-route');
    const policy = page.getByRole('button', { name: 'Admission policy', exact: true });
    await policy.click();
    await page.getByRole('option', { name: 'Allowed senders', exact: true }).click();
    await page.getByRole('button', { name: 'Add Allowed sender IDs', exact: true }).click();
    await page.getByLabel('Allowed sender IDs 1', { exact: true }).fill('local-sender');
    await nextStudioStep(page);
    await expect(page.getByRole('heading', { name: 'Choose an Agent and replies' })).toBeFocused();
    await page.getByText('Customize grouping & access', { exact: true }).click();
    await expect(
      page.getByRole('checkbox', { name: /^Send final answers automatically/ }),
    ).toBeChecked();
    await fillStudioAgent(page);
    await page.getByRole('button', { name: 'Back', exact: true }).click();
    await expect(issuer).toHaveValue('https://relay.example.test');
    await nextStudioStep(page);
    await nextStudioStep(page);
    await expect(page.getByRole('heading', { name: 'Review channel configuration' })).toBeFocused();
    await expect(page.getByRole('heading', { name: 'Configuration ready' })).toBeVisible();
    await page.screenshot({ path: info.outputPath(`channel-review-${width}.png`) });
    expect(writes).toEqual([]);
    await page.getByRole('button', { name: 'Create channel', exact: true }).click();
    await expect(
      page.getByRole('region', { name: 'Review these issues before creating the channel' }),
    ).toContainText('Local result unconfirmed');
    expect(writes).toHaveLength(1);
    expect(JSON.parse(writes[0]!.body!)).toMatchObject({
      name: 'Local review channel',
      sources: [
        {
          issuer: 'https://relay.example.test',
          key_id: 'local-signing',
          route_ids: ['local-route'],
          admission: { type: 'allowlist', sender_ids: ['local-sender'] },
        },
      ],
      profile: { permission: { service_scope: ['chrono-llm-public', 'ornn-api'] } },
    });
    await page.getByRole('button', { name: 'Retry same request', exact: true }).click();
    await expect.poll(() => writes.length).toBe(2);
    expect(writes[1]).toEqual(writes[0]);
    expect(writes[0]!.key).toBeTruthy();
    await expect(page.getByText('Local review channel', { exact: true })).toBeVisible();
    await expect(page.getByRole('button', { name: 'Edit connection' })).toBeDisabled();
  });

  test(`LOCAL channel setup at ${width}px keeps connection and platform consent explicit`, async ({
    page,
    baseURL,
  }) => {
    await page.setViewportSize({ width, height: 1000 });
    const writes = await setup(page, baseURL!);
    await chooseStudioPlatform(page, 'Telegram', 'Relay');
    await page.getByRole('button', { name: 'Messaging platform', exact: true }).click();
    await expect(page.getByRole('option', { name: /slack/ })).toHaveAttribute(
      'aria-disabled',
      'true',
    );
    await page.keyboard.press('Escape');
    await page.getByLabel('NyxID issuer', { exact: true }).fill('https://retained.example.test');
    await chooseStudioPlatform(page, 'Telegram', 'Managed');
    const picker = page.getByRole('button', { name: 'Saved Telegram connection', exact: true });
    await expect(picker).toContainText('Choose a connection');
    await expect(
      page
        .getByRole('group', { name: 'Managed Telegram connection', exact: true })
        .getByRole('button', { name: 'Connection admission policy', exact: true }),
    ).toContainText('Allowed senders');
    await picker.click();
    await expect(page.getByRole('option', { name: /Pending Telegram bot/ })).toHaveAttribute(
      'aria-disabled',
      'true',
    );
    await page.getByRole('option', { name: 'Owned Telegram bot', exact: true }).click();
    await chooseStudioPlatform(page, 'Telegram', 'Relay');
    await expect(page.getByLabel('NyxID issuer', { exact: true })).toHaveValue(
      'https://retained.example.test',
    );
    await chooseStudioPlatform(page, 'Telegram', 'Managed');
    await expect(picker).toContainText('Owned Telegram bot');
    expect(writes).toEqual([]);
  });
}

test('LOCAL a channel editor survives a slow CMA sign-in resolving', async ({ page, baseURL }) => {
  let signedIn!: () => void;
  const identity = new Promise<void>((resolve) => {
    signedIn = resolve;
  });
  const capabilityReads: string[] = [];
  page.on('request', (request) => {
    if (new URL(request.url()).pathname.endsWith('/v1/channel-capabilities'))
      capabilityReads.push(request.url());
  });
  const opened = setup(page, baseURL!, identity);
  // Whatever the Gateway offers before sign-in resolves must survive it resolving.
  await expect(
    page
      .getByRole('status', { name: 'Signing you in', exact: true })
      .or(page.getByRole('button', { name: 'Next', exact: true })),
  ).toBeVisible();
  signedIn();
  const writes = await opened;
  await expect(
    page.getByRole('button', { name: 'Account menu for Local owner', exact: true }),
  ).toBeVisible();
  await expect(page.getByRole('button', { name: 'Next', exact: true })).toBeVisible();
  const name = page.getByLabel('Channel name', { exact: true });
  await name.fill('Draft across sign-in');
  await expect(name).toHaveValue('Draft across sign-in');
  expect(capabilityReads).toHaveLength(1);
  expect(writes).toEqual([]);
});

test('LOCAL disabled managed setup hides new admission and retains a manual draft without connection reads', async ({
  page,
  baseURL,
}) => {
  let connectionReads = 0;
  page.on('request', (request) => {
    if (new URL(request.url()).pathname.endsWith('/v1/channel-connections')) connectionReads++;
  });
  const writes = await setup(page, baseURL!, undefined, false);
  await expect(page.getByRole('radio', { name: 'Managed', exact: true })).toHaveCount(0);
  await page.getByLabel('Channel name', { exact: true }).fill('Retained manual draft');
  await chooseStudioPlatform(page, 'Telegram', 'Relay');
  await nextStudioStep(page);
  await expect(page.getByRole('heading', { name: 'Fix these fields to continue' })).toBeFocused();
  await expect(page.getByLabel('Channel name', { exact: true })).toHaveValue(
    'Retained manual draft',
  );
  await expect(page.getByRole('radio', { name: 'Managed', exact: true })).toBeDisabled();
  expect(connectionReads).toBe(0);
  expect(writes).toEqual([]);
});

for (const expired of [true, false]) {
  test(`LOCAL authorization ${expired ? 'sign-in expiry' : 'management refusal'} keeps the channel draft and makes no writes`, async ({
    page,
    baseURL,
  }) => {
    const writes = await setup(page, baseURL!, undefined, false, true);
    await page.getByLabel('Channel name', { exact: true }).fill('Draft before authorization check');
    await page.route('**/auth/service-authorization', (route) =>
      route.fulfill(
        expired
          ? { status: 401, json: { code: 'not_authenticated' } }
          : {
              json: {
                owner: 'local-owner',
                status: 'unknown',
                management_access: 'unsupported_credential',
              },
            },
      ),
    );
    await page.getByRole('button', { name: 'Account menu for Local owner', exact: true }).click();
    await page.getByRole('menuitem', { name: 'Service authorization', exact: true }).click();
    const dialog = page.getByRole('dialog', { name: 'Service authorization', exact: true });
    if (expired) {
      const login = dialog.getByRole('link', { name: 'Sign in again', exact: true });
      await expect(login).toHaveAttribute('href', '/auth/login?return_to=%2Fevent-gateway');
      await expect(login).toHaveAttribute('target', '_blank');
    } else {
      await expect(dialog).toContainText('Signing in again will not change that access.');
      await expect(dialog.getByRole('link', { name: 'Sign in again', exact: true })).toHaveCount(0);
    }
    await page.keyboard.press('Escape');
    await expect(dialog).not.toBeVisible();
    await expect(page.getByLabel('Channel name', { exact: true })).toHaveValue(
      'Draft before authorization check',
    );
    expect(writes).toEqual([]);
  });
}

channelLifecycleCases();
