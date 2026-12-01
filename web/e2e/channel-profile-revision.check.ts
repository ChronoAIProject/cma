import { expect, test } from '@playwright/test';
import { channelCapabilities, cmaSession, gatewaySession } from '../build/fixtures/eventGateway';
import {
  configurationView,
  newDigest,
  oldDigest,
  publicationReceipt,
  revisionChannel,
  revisionRequest,
} from '../build/fixtures/channelProfileRevision';
import { LocalStartup } from './agent-startup-fixtures';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL future partition scope and keyboard recovery at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      await boundary.route(page, baseURL!);
      await page.setViewportSize({ width, height: 1000 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      let channel = structuredClone(revisionChannel);
      const writes: unknown[] = [];
      const inspections: { partition: string | null; consumer: string | null }[] = [];
      const paths = {
        channel: `/api/event-gateway/v1/channels/${channel.channel_id}`,
      };
      let releaseWrite!: () => void;
      const written = new Promise<void>((done) => {
        releaseWrite = done;
      });
      await page.route('**/auth/session', (route) =>
        route.fulfill({
          json: route.request().url().includes('/api/') ? gatewaySession : cmaSession,
        }),
      );
      await page.route('**/api/v1/bots?**', (route) =>
        route.fulfill({ json: { items: [], next_after: null } }),
      );
      await page.route('**/api/event-gateway/**', async (route) => {
        const request = route.request();
        const url = new URL(request.url());
        if (request.method() === 'PUT' && url.pathname === paths.channel + '/profile-revisions') {
          writes.push(request.postDataJSON());
          if (writes.length === 1) {
            channel = {
              ...channel,
              version: publicationReceipt.version,
              definition: {
                ...channel.definition,
                profile: revisionRequest.profile,
                profile_digest: newDigest,
              },
            };
            await written;
            return route.abort('failed');
          }
          return route.fulfill({ json: publicationReceipt });
        }
        if (request.method() === 'GET') {
          if (url.pathname.endsWith('/auth/session'))
            return route.fulfill({ json: gatewaySession });
          if (url.pathname.endsWith('/channel-capabilities'))
            return route.fulfill({ json: channelCapabilities });
          if (url.pathname.endsWith('/connections')) return route.fulfill({ json: { items: [] } });
          if (url.pathname.endsWith('/activity/stream'))
            return route.fulfill({ contentType: 'text/event-stream', body: ': fixture\n\n' });
          if (url.pathname.endsWith('/v1/channels'))
            return route.fulfill({ json: { items: [channel], next_cursor: null } });
          if (url.pathname === paths.channel + '/configuration-view')
            return route.fulfill({ json: configurationView(channel) });
          if (url.pathname === paths.channel + '/partition') {
            const partition = url.searchParams.get('partition_key');
            const consumer = url.searchParams.get('consumer_id');
            inspections.push({ partition, consumer });
            if (partition === 'unknown')
              return route.fulfill({ status: 404, json: { title: 'No mapping returned' } });
            const existing = partition === 'existing';
            const after = channel.version === publicationReceipt.version;
            const assigned = existing ? oldDigest : newDigest;
            return route.fulfill({
              json: {
                consumer_id: 'default',
                transport_conversation_id: 'fixture-conversation',
                mapping: {
                  binding_id: 'fixture-binding',
                  generation: 1,
                  conversation_id: 'fixture-conversation',
                  agent_id: existing && !after ? '' : 'fixture-agent',
                  state: existing && !after ? 'reserved' : 'ready',
                  agent_status: existing && !after ? null : 'running',
                  ...(after && {
                    profile_drift: {
                      assigned_profile_digest: assigned,
                      prompt: false,
                      skills: false,
                      model: false,
                    },
                  }),
                },
                reset_advice: { eligible: false, reason: null },
                assigned_profile_digest: assigned,
                ...(after && {
                  desired_profile_drift: {
                    profile_digest: newDigest,
                    prompt: existing,
                    skills: false,
                    model: false,
                    service_scope: false,
                  },
                }),
              },
            });
          }
        }
        boundary.unexpected.push(`${request.method()} ${url.pathname}`);
        return route.fulfill({ status: 404, json: { title: 'Unexpected fixture request' } });
      });

      await page.goto('/event-gateway');
      const row = page
        .getByRole('region', { name: 'Channels', exact: true })
        .getByRole('treeitem', { name: /^Team workspace/ });
      if (width === 390 && !(await row.isVisible()))
        await page.getByRole('button', { name: 'Show navigation', exact: true }).click();
      await row.click();
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      const panel = page.getByRole('region', { name: 'Future partition configuration' });
      const open = panel.getByRole('button', { name: 'Show configuration and partition check' });
      await open.focus();
      await page.keyboard.press('Enter');
      await expect(
        panel.getByText(/including partitions that are still waiting for an Agent/),
      ).toBeVisible();
      const partition = panel.getByLabel('Partition key');
      const check = panel.getByRole('button', { name: 'Check partition' });
      async function checkPartition(key: string) {
        await partition.fill(key);
        await check.focus();
        await page.keyboard.press('Enter');
        await expect(check).toBeFocused();
      }
      await checkPartition('existing');
      await expect(panel.getByText(/reserved · Agent status not observed/)).toBeVisible();
      await expect(panel.getByText('Not observed', { exact: true })).toHaveCount(7);
      expect(writes).toEqual([]);

      const prepare = panel.getByRole('button', { name: 'Prepare future partition configuration' });
      await expect(prepare).toBeVisible();
      await prepare.focus();
      await page.keyboard.press('Enter');
      await panel.getByLabel('System prompt').fill('Revised instructions');
      const key = panel.getByLabel('New scoped Agent key');
      const publish = panel.getByRole('button', { name: 'Publish for future partitions' });
      await publish.focus();
      await page.keyboard.press('Enter');
      await expect(panel.getByRole('alert')).toBeFocused();
      await key.fill('synthetic-fixture');
      await publish.focus();
      await page.keyboard.press('Enter');
      await expect(publish).toBeFocused();
      await expect(publish).toHaveAttribute('aria-disabled', 'true');
      await page.keyboard.press('Enter');
      await expect.poll(() => writes.length).toBe(1);
      releaseWrite();

      const retry = panel.getByRole('button', { name: 'Retry original publication' });
      await expect(retry).toBeFocused();
      await expect(key).toHaveValue('');
      await expect(panel.getByRole('heading', { name: 'Publication receipt' })).toHaveCount(0);
      await page.keyboard.press('Enter');
      await expect(panel.getByRole('heading', { name: 'Publication receipt' })).toBeVisible();
      await expect(publish).toBeFocused();
      await expect(panel.getByText('Channel version 8 · Profile revision 2')).toBeVisible();
      expect(writes).toEqual([revisionRequest, revisionRequest]);

      await checkPartition('existing');
      await expect(panel.getByText(/Independent observation/)).toBeVisible();
      const assigned = panel.getByRole('heading', { name: 'Assigned configuration' }).locator('..');
      const desired = panel.getByRole('heading', { name: 'Agent vs future default' }).locator('..');
      await expect(assigned.getByText(oldDigest)).toBeVisible();
      await expect(desired.getByText('Different', { exact: true })).toBeVisible();
      await checkPartition('new');
      await expect(assigned.getByText(newDigest)).toBeVisible();
      await expect(desired.getByText('Different', { exact: true })).toHaveCount(0);
      await page.screenshot({
        path: info.outputPath('partition-comparison.png'),
        animations: 'disabled',
      });

      await checkPartition('unknown');
      await expect(panel.getByRole('alert')).toContainText(
        'assignment and Agent state are unknown',
      );
      await expect(check).toBeFocused();
      await expect(panel.getByRole('heading', { name: 'Assigned configuration' })).toHaveCount(0);
      expect(inspections).toEqual(
        ['existing', 'existing', 'new', 'unknown'].map((partition) => ({
          partition,
          consumer: 'default',
        })),
      );
      expect(boundary.unexpected).toEqual([]);
      expect(
        await page.evaluate(() =>
          JSON.stringify([Object.entries(localStorage), Object.entries(sessionStorage)]).includes(
            'synthetic-fixture',
          ),
        ),
      ).toBe(false);
    });
  }
}
