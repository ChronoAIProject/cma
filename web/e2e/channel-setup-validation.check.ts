import { test, expect, type Page } from '@playwright/test';
import {
  chooseStudioPlatform,
  fillStudioAgent,
  nextStudioStep,
  setup,
} from './channel-setup.fixture';
import { registerRedesignChannelCases } from './redesign-channel.cases';
import { registerChannelActivityAccessibilityCases } from './channel-activity-accessibility.cases';
import { registerChannelAdmissionCases } from './channel-admission.cases';
import { registerChannelDefaultTargetsCases } from './channel-default-targets.cases';
import { registerChannelExecutorReceiptCases } from './channel-executor-receipt.cases';
import { registerChannelPartitionRecoveryCases } from './channel-partition-recovery.cases';
import { registerChannelStudioRecoveryCases } from './channel-studio-recovery.cases';
import { expectFieldError, expectFieldErrorCleared } from './field-error';

registerRedesignChannelCases();
registerChannelActivityAccessibilityCases();
registerChannelAdmissionCases();
registerChannelDefaultTargetsCases();
registerChannelPartitionRecoveryCases();
registerChannelExecutorReceiptCases();
registerChannelStudioRecoveryCases();

async function completeRequiredFields(page: Page) {
  await page.getByLabel('Channel name', { exact: true }).fill('Validation draft');
  await chooseStudioPlatform(page, 'Telegram', 'Relay');
  await page.getByLabel('NyxID issuer', { exact: true }).fill('https://relay.example.test');
  await page.getByLabel('Signing key ID', { exact: true }).fill('local-signing');
  await page.getByLabel('Route IDs 1', { exact: true }).fill('local-route');
}

async function openReview(page: Page) {
  await nextStudioStep(page);
  await fillStudioAgent(page);
  await nextStudioStep(page);
  await expect(page.getByRole('heading', { name: 'Configuration ready' })).toBeVisible();
}

const reviewIssues = (page: Page) =>
  page.getByRole('region', { name: 'Review these issues before creating the channel' });

async function addSecondRelay(page: Page) {
  await page.getByRole('button', { name: 'Add source', exact: true }).click();
  await chooseStudioPlatform(page, 'Lark / Feishu', 'Relay');
  await page.getByLabel('NyxID issuer', { exact: true }).fill('https://second.example.test');
  await page.getByLabel('Signing key ID', { exact: true }).fill('second-signing');
  await page.getByLabel('Route IDs 1', { exact: true }).fill('second-route');
}

test('LOCAL custom attachment origins validate the edited row before submission', async ({
  page,
  baseURL,
}) => {
  const writes = await setup(page, baseURL!);
  await chooseStudioPlatform(page, 'Custom webhook');
  await page.getByText('Payload options', { exact: true }).click();
  await page.getByLabel('Accept event attachments', { exact: true }).check();
  const add = page.getByRole('button', { name: 'Add Allowed HTTPS origins', exact: true });
  await add.click();
  const first = page.getByLabel('Allowed HTTPS origins 1', { exact: true });
  await first.fill('https://example.org');
  await add.click();
  const second = page.getByLabel('Allowed HTTPS origins 2', { exact: true });
  const message = 'Enter an HTTPS origin without a path, such as https://example.org.';

  for (const invalid of ['https://example.org/files', 'http://example.org']) {
    await second.fill(invalid);
    await second.press('Tab');
    await expectFieldError(second, message);
    await expectFieldErrorCleared(first);
    await expect(first).toHaveValue('https://example.org');
    await second.fill('https://files.example.org:8443');
    await second.press('Tab');
    await expectFieldErrorCleared(second);
    await expect(second).toHaveValue('https://files.example.org:8443');
  }
  expect(writes).toHaveLength(0);
});

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL channel identifier corrections at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      await page.setViewportSize({ width, height: 1000 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      const writes = await setup(page, baseURL!);
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      await chooseStudioPlatform(page, 'Custom webhook');
      const name = page.getByRole('textbox', { name: 'Channel name', exact: true });
      await name.fill('   ');
      await nextStudioStep(page);
      await page.getByRole('button', { name: /Channel name: Enter a channel name/ }).click();
      await expect(name).toBeFocused();
      await expectFieldError(
        name,
        'Enter a channel name.',
        'Required. 0 / 80 bytes Enter a channel name.',
      );
      expect(writes).toHaveLength(0);
      for (const maximum of ['a'.repeat(80), '测'.repeat(26) + 'AB']) {
        await name.fill(maximum + 'C');
        await nextStudioStep(page);
        await page.getByRole('button', { name: /Channel name: Use no more/ }).click();
        await expect(name).toBeFocused();
        await expectFieldError(
          name,
          'Use no more than 80 UTF-8 bytes.',
          'Required. 81 / 80 bytes Use no more than 80 UTF-8 bytes.',
        );
        expect(writes).toHaveLength(0);
        await name.fill(maximum);
        await expectFieldErrorCleared(name);
      }
      await name.fill('Validation draft');
      await expectFieldErrorCleared(name);
      const reference = page.getByLabel('HMAC key ID', { exact: true });
      for (const invalid of ['', '   ', ' leading']) {
        await reference.fill(invalid);
        await expect(reference).toHaveAttribute('aria-invalid', 'true');
        await nextStudioStep(page);
        await page.getByRole('button', { name: /^HMAC key ID:/ }).click();
        await expect(reference).toBeFocused();
        expect(writes).toHaveLength(0);
      }
      await page.getByRole('button', { name: 'Add HMAC credential', exact: true }).click();
      await page.getByLabel('HMAC 1 key ID', { exact: true }).fill('events_1');
      await page.getByLabel('HMAC 1 secret', { exact: true }).fill('Zml4dHVyZQ==');
      await reference.fill('events_1');
      await expect(reference).not.toHaveAttribute('aria-invalid', 'true');
      await page.getByText('Payload options', { exact: true }).click();
      await page.getByLabel('Accept event attachments', { exact: true }).check();
      const attachmentPath = page.getByLabel('Attachment list path', { exact: true });
      const attachmentHint = 'Required. Path inside event data, for example /attachments.';
      const slashError = 'Start the attachment list path with /.';
      await attachmentPath.fill('nested/files');
      await attachmentPath.press('Tab');
      await expectFieldError(attachmentPath, slashError, `${attachmentHint} ${slashError}`);
      await nextStudioStep(page);
      await page
        .getByRole('button', { name: /Attachment.*Start the attachment list path/ })
        .click();
      await expect(attachmentPath).toBeFocused();
      expect(writes).toHaveLength(0);

      await attachmentPath.fill('');
      await attachmentPath.press('Tab');
      const requiredError = await attachmentPath.evaluate(
        (input: HTMLInputElement) => input.validationMessage,
      );
      expect(requiredError).toBeTruthy();
      expect(requiredError).not.toBe(slashError);
      await expectFieldError(attachmentPath, requiredError, `${attachmentHint} ${requiredError}`);

      await attachmentPath.fill('/nested/files');
      await attachmentPath.press('Tab');
      await expectFieldErrorCleared(attachmentPath);
      await nextStudioStep(page);
      await fillStudioAgent(page);
      const queueSettings = page.getByText('Advanced Agent identity and queue', { exact: true });
      if ((await queueSettings.locator('..').getAttribute('open')) === null)
        await queueSettings.click();
      const wait = page.getByRole('spinbutton', { name: 'Maximum wait (seconds)' });
      await wait.fill('-1');
      await wait.press('Tab');
      const nativeError = await wait.evaluate((input: HTMLInputElement) => input.validationMessage);
      expect(nativeError).not.toBe('');
      await expectFieldError(
        wait,
        nativeError,
        `Changes to the queue wait apply to new messages. ${nativeError}`,
      );
      expect(writes).toHaveLength(0);
      await nextStudioStep(page);
      await page.getByRole('button', { name: /Maximum wait/ }).click();
      await expect(wait).toBeFocused();
      await wait.fill('300');
      await expectFieldErrorCleared(wait);
      await page.getByText('Advanced provider settings', { exact: true }).click();
      const provider = page.getByLabel('Provider', { exact: true });
      for (const invalid of ['', '   ', 'Invalid.Provider']) {
        await provider.fill(invalid);
        await expect(provider).toHaveAccessibleDescription(/lowercase ASCII/);
        await nextStudioStep(page);
        await page
          .getByRole('region', { name: 'Fix these fields to continue' })
          .getByRole('button', { name: /^Provider:/ })
          .click();
        await expect(provider).toBeFocused();
        expect(writes).toHaveLength(0);
      }
      await provider.scrollIntoViewIfNeeded();
      await page.screenshot({
        path: info.outputPath('invalid-provider.png'),
        animations: 'disabled',
      });
      await provider.fill('cma_codex');
      await expect(provider).not.toHaveAttribute('aria-invalid', 'true');
      await nextStudioStep(page);
      await page.getByRole('button', { name: 'Create channel', exact: true }).click();
      await expect.poll(() => writes.length).toBe(1);
      expect(JSON.parse(writes[0]!.body!)).toMatchObject({
        provider: { slug: 'cma_codex' },
        sources: [
          { auth: { type: 'hmac', key_id: 'events_1' }, attachments: { pointer: '/nested/files' } },
        ],
      });
    });
  }
}

for (const width of [390, 1440]) {
  for (const kind of ['allowlist', 'second producer scoped', 'managed connection'] as const) {
    test(`LOCAL ${width}px ${kind} refusal focuses only its admission policy`, async ({
      page,
      baseURL,
    }) => {
      await page.setViewportSize({ width, height: 1000 });
      await setup(page, baseURL!);
      await completeRequiredFields(page);
      const second = kind === 'second producer scoped';
      const managed = kind === 'managed connection';
      if (managed) {
        await chooseStudioPlatform(page, 'Telegram', 'Managed');
        await page.getByRole('button', { name: 'Saved Telegram connection', exact: true }).click();
        await page.getByRole('option', { name: 'Owned Telegram bot', exact: true }).click();
      } else if (second) {
        await addSecondRelay(page);
      }
      const policy = page.getByRole('group', {
        name: managed ? 'Connection admission' : 'Admission',
        exact: true,
      });
      if (!managed) {
        await policy.getByRole('button', { name: 'Admission policy', exact: true }).click();
        await page
          .getByRole('option', {
            name: second ? 'Sender, chat and group rules' : 'Allowed senders',
            exact: true,
          })
          .click();
      }
      if (second) {
        await policy.getByRole('button', { name: 'Senders policy', exact: true }).click();
        await page.getByRole('option', { name: 'allowlist', exact: true }).click();
      }
      const label = second ? 'Senders IDs' : 'Allowed sender IDs';
      for (const index of [1, 2]) {
        await policy.getByRole('button', { name: `Add ${label}`, exact: true }).click();
        await policy.getByLabel(`${label} ${index}`, { exact: true }).fill('duplicate-sender');
      }
      const requests: string[] = [];
      const path = `/sources/${second ? 1 : 0}/admission${second ? '/senders' : ''}`;
      await page.route('**/api/event-gateway/v1/channels', (route) => {
        if (route.request().method() !== 'POST') return route.fallback();
        requests.push(route.request().postData()!);
        return route.fulfill({ status: 400, json: { detail: `${path}: values must be unique` } });
      });
      await openReview(page);
      expect(requests).toHaveLength(0);
      await page.getByRole('button', { name: 'Create channel', exact: true }).click();
      const summary = reviewIssues(page);
      await expect(summary.getByRole('heading')).toBeFocused();
      await summary.getByRole('button', { name: /values must be unique/ }).click();
      const target = policy.getByLabel(`${label} 1`, { exact: true });
      await expect(target).toBeFocused();
      await expect(target).toHaveAccessibleDescription(/values must be unique/);
      for (const index of [1, 2])
        await expect(policy.getByLabel(`${label} ${index}`, { exact: true })).toHaveValue(
          'duplicate-sender',
        );
      await expect(page.getByLabel('Channel name', { exact: true })).toHaveValue(
        'Validation draft',
      );
      expect(requests).toHaveLength(1);
      const body = JSON.parse(requests[0]!);
      const admission = managed
        ? body.connection_admission
        : body.sources[second ? 1 : 0].admission;
      expect(admission.type).toBe(second ? 'scoped' : 'allowlist');
      expect(second ? admission.senders.ids : admission.sender_ids).toEqual([
        'duplicate-sender',
        'duplicate-sender',
      ]);
      if (second) expect(body.sources[0].admission).toEqual({ type: 'all' });
    });
  }
}

test('LOCAL a rejected second producer reveals only its own connection fields', async ({
  page,
  baseURL,
}) => {
  await setup(page, baseURL!);
  await completeRequiredFields(page);
  await addSecondRelay(page);
  await page.getByRole('button', { name: 'Add Route IDs', exact: true }).click();
  await page.getByLabel('Route IDs 2', { exact: true }).fill('second-route');
  const pick = page.getByRole('button', { name: 'Editing source' });
  await pick.click();
  await page.getByRole('option', { name: 'Telegram · Relay', exact: true }).click();
  await page.route('**/api/event-gateway/v1/channels', (route) =>
    route.request().method() === 'POST'
      ? route.fulfill({
          status: 400,
          json: { detail: '/sources/1/route_ids: values must be unique' },
        })
      : route.fallback(),
  );
  await openReview(page);
  await page.getByRole('button', { name: 'Create channel', exact: true }).click();
  await reviewIssues(page)
    .getByRole('button', { name: /values must be unique/ })
    .click();
  const firstRoute = page.getByLabel('Route IDs 1', { exact: true });
  await expect(firstRoute).toBeFocused();
  await expect(firstRoute).toHaveValue('second-route');
  await expect(page.getByLabel('Route IDs 2', { exact: true })).toHaveValue('second-route');
  await pick.click();
  await page.getByRole('option', { name: 'Telegram · Relay', exact: true }).click();
  await expect(firstRoute).toHaveValue('local-route');
});

for (const width of [390, 1440]) {
  test(`LOCAL ${width}px duplicate routes reveal the rejected producer and retain the corrected draft`, async ({
    page,
    baseURL,
  }) => {
    await page.setViewportSize({ width, height: 1000 });
    await setup(page, baseURL!);
    await completeRequiredFields(page);
    const requests: { body: string | null; key: string | undefined }[] = [];
    await page.route('**/api/event-gateway/v1/channels', (route) => {
      if (route.request().method() !== 'POST') return route.fallback();
      requests.push({
        body: route.request().postData(),
        key: route.request().headers()['idempotency-key'],
      });
      return route.fulfill({
        status: requests.length === 1 ? 400 : 503,
        json: {
          detail:
            requests.length === 1
              ? '/sources/0/route_ids: values must be unique'
              : 'Local result unconfirmed',
        },
      });
    });
    await page.getByRole('button', { name: 'Add Route IDs', exact: true }).click();
    await page.getByLabel('Route IDs 2', { exact: true }).fill('local-route');
    await openReview(page);
    await page.getByRole('button', { name: 'Create channel', exact: true }).click();
    await reviewIssues(page)
      .getByRole('button', { name: /values must be unique/ })
      .click();
    const first = page.getByLabel('Route IDs 1', { exact: true });
    await expect(first).toBeVisible();
    await expect(first).toBeFocused();
    await expect(first).toHaveAccessibleDescription(/values must be unique/);
    await expect(page.getByLabel('Route IDs 2', { exact: true })).toHaveValue('local-route');
    await page.getByLabel('Route IDs 2', { exact: true }).fill('corrected-route');
    await openReview(page);
    await page.getByRole('button', { name: 'Create channel', exact: true }).click();
    await expect(reviewIssues(page)).toContainText('Local result unconfirmed');
    expect(requests).toHaveLength(2);
    expect(JSON.parse(requests[1]!.body!).sources[0].route_ids).toEqual([
      'local-route',
      'corrected-route',
    ]);
    expect(requests[1]!.key).not.toBe(requests[0]!.key);
    await expect(page.getByText('Validation draft', { exact: true })).toBeVisible();
    await page.getByRole('button', { name: 'Retry same request', exact: true }).click();
    await expect.poll(() => requests.length).toBe(3);
    expect(requests[2]).toEqual(requests[1]);
  });

  test(`LOCAL ${width}px profile errors reveal the exact nested expert field`, async ({
    page,
    baseURL,
  }) => {
    await page.setViewportSize({ width, height: 1000 });
    await setup(page, baseURL!);
    await completeRequiredFields(page);
    await nextStudioStep(page);
    await fillStudioAgent(page);
    const serverUrl = 'https://tools.example.test';
    const serverField = page.getByLabel('Server 1 URL', { exact: true });
    await page.getByText('Advanced Agent tools and environment', { exact: true }).click();
    await page.getByRole('button', { name: 'Add MCP server', exact: true }).click();
    await serverField.fill(serverUrl);
    await page.getByText('Advanced Agent tools and environment', { exact: true }).click();
    await page.route('**/api/event-gateway/v1/channels', (route) =>
      route.request().method() === 'POST'
        ? route.fulfill({
            status: 400,
            json: { detail: '/profile/context/mcp_servers/0/url: host is not allowed' },
          })
        : route.fallback(),
    );
    await nextStudioStep(page);
    await page.getByRole('button', { name: 'Create channel', exact: true }).click();
    await reviewIssues(page)
      .getByRole('button', { name: /host is not allowed/ })
      .click();
    await expect(serverField).toBeVisible();
    await expect(serverField).toBeFocused();
    await expect(serverField).toHaveValue(serverUrl);
  });

  test(`LOCAL ${width}px unmapped refusals keep summary focus and preserve unrelated settings`, async ({
    page,
    baseURL,
  }) => {
    await page.setViewportSize({ width, height: 1000 });
    await setup(page, baseURL!);
    await completeRequiredFields(page);
    let requests = 0;
    await page.route('**/api/event-gateway/v1/channels', (route) => {
      if (route.request().method() !== 'POST') return route.fallback();
      requests++;
      return route.fulfill({
        status: 400,
        json: { detail: 'Provider refused this configuration.' },
      });
    });
    await chooseStudioPlatform(page, 'Telegram', 'Managed');
    await nextStudioStep(page);
    const connectionIssue = page.getByRole('region', { name: 'Fix these fields to continue' });
    await expect(connectionIssue).toContainText(/Choose a ready.*managed connection/i);
    await expect(connectionIssue.getByRole('heading')).toBeFocused();
    expect(requests).toBe(0);
    await chooseStudioPlatform(page, 'Telegram', 'Relay');
    await expect(page.getByLabel('NyxID issuer', { exact: true })).toHaveValue(
      'https://relay.example.test',
    );
    await openReview(page);
    await page.getByRole('button', { name: 'Create channel', exact: true }).click();
    await expect(reviewIssues(page).getByRole('heading')).toBeFocused();
    await expect(reviewIssues(page)).toContainText('Provider refused this configuration.');
    await expect(reviewIssues(page).getByRole('button')).toHaveCount(0);
    await page.getByRole('button', { name: 'Edit connection', exact: true }).click();
    await expect(page.getByLabel('Channel name', { exact: true })).toHaveValue('Validation draft');
    expect(requests).toBe(1);
  });
}
