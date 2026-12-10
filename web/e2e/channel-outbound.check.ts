import { test, expect } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import {
  channelCapabilities,
  cmaSession,
  gatewaySession,
  teamChannel,
} from '../build/fixtures/eventGateway';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL producer retains the failed delivery at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      await boundary.route(page, baseURL!);
      await page.route('**/auth/session', (route) => route.fulfill({ json: cmaSession }));
      await page.route('**/api/v1/bots?**', (route) =>
        route.fulfill({ json: { items: [], next_after: null } }),
      );
      const calls: { method: string; path: string; key: string | undefined; body: unknown }[] = [];
      const base = '/api/event-gateway/v1/channels/channel-local/outbound-messages';
      const receipt = (delivery_id: string, status: string) => ({
        delivery_id,
        route_id: 'telegram-team-route',
        status,
        expires_at: 2000000000,
        rendering: { outcome: 'rendered' },
        delivery:
          status === 'committed' ? { outcome: 'unknown', reason: 'provider_failure' } : null,
      });
      await page.route('**/api/event-gateway/**', async (route) => {
        const request = route.request();
        const url = new URL(request.url());
        if (url.origin !== new URL(baseURL!).origin) {
          boundary.unexpected.push('Off-origin gateway request');
          return route.abort();
        }
        const path = url.pathname;
        const method = request.method();
        if (path.startsWith(base)) {
          calls.push({
            method,
            path,
            key: request.headers()['idempotency-key'],
            body: request.postDataJSON(),
          });
          if (path === base && method === 'POST') {
            const id = [
              'original-delivery',
              'separate-delivery',
              'expired-delivery',
              'keyboard-delivery',
            ][calls.filter((call) => call.path === base).length - 1];
            if (!id) throw new Error('Unexpected new delivery');
            return route.fulfill({ status: 201, json: receipt(id, 'prepared') });
          }
          const id = path.slice(base.length + 1).split('/')[0]!;
          if (method === 'DELETE') return route.fulfill({ json: receipt(id, 'cancelled') });
          if (id === 'expired-delivery' && method === 'POST' && path.endsWith('/send'))
            return route.fulfill({ status: 410, json: { detail: 'outbound_preparation_expired' } });
          if (
            (method === 'GET' && !path.endsWith('/send')) ||
            (method === 'POST' && path.endsWith('/send'))
          )
            return route.fulfill({
              json: {
                ...receipt(id, 'committed'),
                delivery:
                  method === 'GET'
                    ? { outcome: 'unknown', reason: 'provider_failure' }
                    : id === 'original-delivery'
                      ? { outcome: 'unknown' }
                      : { outcome: 'confirmed' },
              },
            });
        }
        if (method === 'GET') {
          if (path.endsWith('/auth/session')) return route.fulfill({ json: gatewaySession });
          if (path.endsWith('/v1/channel-capabilities'))
            return route.fulfill({ json: channelCapabilities });
          if (path.endsWith('/v1/connections')) return route.fulfill({ json: { items: [] } });
          if (path.endsWith('/activity/stream'))
            return route.fulfill({ contentType: 'text/event-stream', body: ': no activity\n\n' });
          if (path.endsWith('/v1/channels'))
            return route.fulfill({
              json: {
                items: [
                  {
                    ...teamChannel,
                    definition: {
                      ...teamChannel.definition,
                      sources: teamChannel.definition.sources.slice(0, 2),
                    },
                  },
                ],
                next_cursor: null,
              },
            });
        }
        boundary.unexpected.push(`${method} ${path}`);
        return route.fulfill({ status: 404, json: { detail: 'Unexpected local request' } });
      });
      await page.setViewportSize({ width, height: 1000 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      async function openProducer() {
        await page.goto('/event-gateway');
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
        const row = page
          .getByRole('treeitem', { includeHidden: true })
          .filter({ hasText: 'Team workspace' });
        await expect(row).toBeAttached();
        if (!(await row.isVisible()))
          await page.getByRole('button', { name: 'Show navigation' }).click();
        await page
          .getByRole('region', { name: 'Channels' })
          .getByRole('treeitem', { name: /^Team workspace/ })
          .click();
        await page
          .getByRole('region', { name: 'Delivery map' })
          .getByRole('button', { name: 'Producer: Telegram, NyxID relay' })
          .click();
        await page
          .getByRole('complementary', { name: 'Telegram', exact: true })
          .getByRole('tab', { name: 'Send Message', exact: true })
          .click();
      }
      await openProducer();
      const composer = page.getByRole('region', { name: 'Send to saved destination' });
      const accessibility = await page.context().newCDPSession(page);
      await accessibility.send('Accessibility.enable');
      const attachmentGroups = async () => {
        const { nodes } = await accessibility.send('Accessibility.getFullAXTree');
        return nodes.filter(
          (node) => node.role?.value === 'group' && /^Attachment \d+$/.test(node.name?.value),
        );
      };
      const addAttachment = composer.getByRole('button', { name: 'Add media attachment' });
      const attachmentCount = width === 390 ? 2 : 3;
      for (let index = 1; index <= attachmentCount; index++) {
        await addAttachment.click();
        await composer
          .getByLabel(`HTTPS URL ${index}`, { exact: true })
          .fill(`https://media.example/attachment-${index}.png`);
      }
      const beforeRemoval = Array.from(
        { length: attachmentCount },
        (_, index) => `Attachment ${index + 1}`,
      );
      const remove = (index: number) =>
        composer.getByRole('button', { name: `Remove attachment ${index}`, exact: true });
      const groups = await attachmentGroups();
      expect(groups.map((node) => node.name?.value)).toEqual(beforeRemoval);
      const survivingGroup = groups.at(-1)!;
      await accessibility.send('Accessibility.getChildAXNodes', { id: survivingGroup.parentId! });
      let updatedName = survivingGroup.name?.value;
      accessibility.on('Accessibility.nodesUpdated', ({ nodes }) => {
        const update = nodes.find((node) => node.nodeId === survivingGroup.nodeId);
        if (update) updatedName = update.name?.value;
      });
      await remove(attachmentCount - 1).click();
      await expect.poll(() => updatedName).toBe(`Attachment ${attachmentCount - 1}`);
      expect((await attachmentGroups()).map((node) => node.name?.value)).toEqual(
        beforeRemoval.slice(0, -1),
      );
      const last = composer.getByRole('group', {
        name: `Attachment ${attachmentCount - 1}`,
        exact: true,
      });
      await expect(last).toHaveAttribute('aria-label', `Attachment ${attachmentCount - 1}`);
      await expect(
        last.getByLabel(`HTTPS URL ${attachmentCount - 1}`, { exact: true }),
      ).toHaveValue(`https://media.example/attachment-${attachmentCount}.png`);
      await expect(
        last.getByRole('button', { name: `Remove attachment ${attachmentCount - 1}`, exact: true }),
      ).toBeVisible();
      for (let index = attachmentCount - 1; index >= 1; index--) await remove(index).click();
      await accessibility.detach();
      await composer.getByLabel('Message text').fill('Synthetic original message');
      await composer.getByRole('button', { name: 'Review message', exact: true }).click();
      await expect(
        composer.getByRole('button', { name: 'Send message', exact: true }),
      ).toBeEnabled();
      expect(calls).toHaveLength(1);
      await composer.getByRole('button', { name: 'Send message', exact: true }).click();
      await expect(composer.getByRole('status')).toContainText('in progress or uncertain');
      await expect(composer.getByRole('status')).toBeFocused();
      await expect(composer.getByRole('button', { name: 'Start a separate message' })).toHaveCount(
        0,
      );
      const warning =
        'Sending failed. The provider reported an error. Delivery is unconfirmed; some or all of the message may have been sent.';
      for (const count of [3, 4]) {
        await composer.getByRole('button', { name: 'Check delivery status', exact: true }).click();
        await expect(
          composer.getByRole('button', { name: 'Check delivery status', exact: true }),
        ).toBeEnabled();
        expect(calls).toHaveLength(count);
        await expect(composer.getByRole('status')).toHaveText(warning);
        if (count === 3) await expect(composer.getByRole('status')).toBeFocused();
      }
      await openProducer();
      await expect(composer.getByRole('status')).toHaveText(warning);
      expect(calls.map((call) => call.method)).toEqual(['POST', 'POST', 'GET', 'GET']);
      const start = composer.getByRole('button', { name: 'Start a separate message', exact: true });
      await expect(start).toBeDisabled();
      await composer.getByRole('checkbox', { name: /I understand/ }).check();
      await start.click();
      await expect(composer.getByLabel('Message text')).toHaveValue('');
      const previous = composer.getByRole('region', { name: 'Previous unconfirmed delivery' });
      await expect(previous.getByRole('status')).toHaveText(warning);
      await expect(previous).toContainText('Synthetic original message');
      await expect(previous).toContainText('original-delivery');
      expect(calls).toHaveLength(4);
      await previous.scrollIntoViewIfNeeded();
      await expect(previous.getByRole('status')).toBeVisible();
      await page.screenshot({
        path: info.outputPath('outbound-retained-provider-failure.png'),
        animations: 'disabled',
      });
      await openProducer();
      await expect(previous.getByRole('status')).toHaveText(warning);
      await previous.getByRole('button', { name: 'Check previous delivery status' }).click();
      await expect(
        previous.getByRole('button', { name: 'Check previous delivery status' }),
      ).toBeEnabled();
      expect(calls[4]).toMatchObject({ method: 'GET', path: `${base}/original-delivery` });
      const firstLine = '短行甲';
      const secondLine = 'Short B';
      const lastParagraph = `Synthetic separate message ${'wrapped'.repeat(24)} End.`;
      const separateMessage = `${firstLine}\n${secondLine}\n\n${lastParagraph}`;
      await composer.getByLabel('Message text').fill(separateMessage);
      expect(calls).toHaveLength(5);
      await composer.getByRole('button', { name: 'Review message', exact: true }).click();
      await expect(
        composer.getByRole('button', { name: 'Send message', exact: true }),
      ).toBeEnabled();
      expect(calls).toHaveLength(6);
      expect(calls[5]?.key).toBeTruthy();
      expect(calls[5]?.key).not.toBe(calls[0]?.key);
      expect(calls[5]?.body).toMatchObject({ message: { text: separateMessage } });
      const preview = composer.locator('p').filter({ hasText: firstLine });
      await expect(preview).toBeVisible();
      const layout = await preview.evaluate(
        (element, lines) => {
          const text = element.firstChild!;
          const bounds = element.getBoundingClientRect();
          const range = document.createRange();
          const rangeAt = (start: number, end: number) => {
            range.setStart(text, start);
            range.setEnd(text, end);
            return range.getBoundingClientRect();
          };
          const first = rangeAt(0, 1);
          const second = rangeAt(lines.first + 1, lines.first + 2);
          const paragraphStart = lines.first + lines.second + 3;
          const paragraph = rangeAt(paragraphStart, paragraphStart + 1);
          const finalCharacter = rangeAt(text.textContent!.length - 1, text.textContent!.length);
          return {
            explicitBreak: second.top > first.top,
            blankLine: paragraph.top - second.top > second.top - first.top,
            fits: element.scrollWidth <= element.clientWidth + 1,
            endVisible:
              finalCharacter.right <= bounds.right + 1 &&
              finalCharacter.bottom <= bounds.bottom + 1,
          };
        },
        { first: firstLine.length, second: secondLine.length },
      );
      expect(layout).toEqual({
        explicitBreak: true,
        blankLine: true,
        fits: true,
        endVisible: true,
      });
      await composer.getByRole('button', { name: 'Send message', exact: true }).click();
      await expect(
        composer.getByRole('button', { name: 'New message', exact: true }),
      ).toBeEnabled();
      await expect(
        composer.getByRole('status').filter({ hasText: 'The platform accepted' }),
      ).toBeFocused();
      expect(calls[6]).toMatchObject({
        method: 'POST',
        path: `${base}/separate-delivery/send`,
        body: { text: separateMessage },
      });
      await composer.getByRole('button', { name: 'New message', exact: true }).click();
      await composer.getByLabel('Message text').fill('Synthetic expiring message');
      if (theme === 'dark') {
        await addAttachment.click();
        await composer.getByRole('button', { name: 'Media type 1' }).click();
        await page.getByRole('option', { name: 'Audio', exact: true }).click();
        await composer
          .getByLabel('HTTPS URL 1', { exact: true })
          .fill('https://media.example/preview.mp3');
      }
      await composer.getByRole('button', { name: 'Review message', exact: true }).click();
      await composer.getByRole('button', { name: 'Send message', exact: true }).click();
      const expired = composer.getByRole('status').filter({ hasText: 'can no longer be sent' });
      await expect(expired).toBeFocused();
      await expect(composer.getByRole('button', { name: 'Cancel', exact: true })).toBeVisible();
      await expect(
        composer.getByRole('button', { name: 'Check delivery status', exact: true }),
      ).toBeVisible();
      await expect(composer.getByRole('button', { name: 'Send message', exact: true })).toHaveCount(
        0,
      );
      const journals = await page.evaluate(() =>
        Object.entries(sessionStorage)
          .filter(([key]) => key.startsWith('cma:channel-outbound:'))
          .map(([key, value]) => ({ key, saved: JSON.parse(value) })),
      );
      expect(journals).toHaveLength(2);
      expect(journals.find((item) => item.key.endsWith(':previous'))?.saved.intent.draft.key).toBe(
        calls[0]?.key,
      );
      await composer.getByRole('button', { name: 'Cancel', exact: true }).click();
      await expect(composer.getByText('Cancelled before sending.')).toBeVisible();
      await page
        .getByRole('complementary', { name: 'Telegram' })
        .getByRole('button', { name: 'Close' })
        .click();
      await page.getByRole('button', { name: 'Add producer', exact: true }).click();
      const newProducer = page.getByRole('complementary', { name: 'New producer' });
      const producerType = newProducer.getByRole('button', {
        name: 'Producer 3 connection type',
        exact: true,
      });
      await producerType.click();
      await page.getByRole('option', { name: 'Custom event', exact: true }).click();
      await expect(producerType).toHaveText('Custom event');
      await newProducer.getByRole('tab', { name: 'Send Message', exact: true }).click();
      await expect(
        newProducer.getByText('Save this source before sending a message.'),
      ).toBeVisible();
      await expect(
        newProducer.getByRole('button', { name: 'Send message', exact: true }),
      ).toHaveCount(0);
      await expect(composer).toHaveCount(0);
      await newProducer.getByRole('button', { name: 'Close' }).click();
      const map = page.getByRole('region', { name: 'Delivery map' });
      await map.getByRole('button', { name: 'Producer: WhatsApp, NyxID relay' }).click();
      await page
        .getByRole('complementary', { name: 'WhatsApp' })
        .getByRole('tab', { name: 'Send Message', exact: true })
        .click();
      await expect(composer).toHaveCount(0);
      await page
        .getByRole('complementary', { name: 'WhatsApp' })
        .getByRole('button', { name: 'Close' })
        .click();
      await map.getByRole('button', { name: 'Producer: Telegram, NyxID relay' }).click();
      await page
        .getByRole('complementary', { name: 'Telegram', exact: true })
        .getByRole('tab', { name: 'Send Message', exact: true })
        .click();
      await expect(composer.getByText('Cancelled before sending.')).toBeVisible();
      await expect(composer.getByText('Synthetic expiring message')).toBeVisible();
      await expect(previous).toContainText('Synthetic original message');
      expect(calls.at(-1)).toMatchObject({ method: 'DELETE', path: `${base}/expired-delivery` });
      expect(calls).toHaveLength(10);
      await page
        .getByRole('complementary', { name: 'Telegram' })
        .getByRole('button', { name: 'Close' })
        .click();
      await map.getByRole('button', { name: /^Consumer: Nyxbot reviewer,/ }).click();
      const consumer = page.getByRole('complementary', { name: 'Nyxbot reviewer', exact: true });
      await consumer.getByRole('tab', { name: 'Send Message', exact: true }).click();
      const consumerSend = consumer.getByRole('tabpanel', { name: 'Send Message', exact: true });
      await expect(consumerSend).toBeVisible();
      await expect
        .soft(consumerSend.getByRole('region', { name: 'Send to saved destination' }))
        .toHaveCount(0);
      await expect
        .soft(consumerSend.getByRole('region', { name: 'Previous unconfirmed delivery' }))
        .toHaveCount(0);
      await consumer.getByRole('button', { name: 'Close' }).click();
      await map.getByRole('button', { name: /^Channel: Team workspace/ }).click();
      const channelSettings = page.getByRole('complementary', { name: 'Channel settings' });
      await channelSettings.getByRole('tab', { name: 'Send Message', exact: true }).click();
      const newMessage = composer.getByRole('button', { name: 'New message', exact: true });
      await newMessage.press('Enter');
      const producerDialog = page.getByRole('complementary', { name: 'Telegram', exact: true });
      const message = producerDialog.getByRole('textbox', { name: 'Message text' });
      await expect(message).toBeFocused();
      await expect(message).toBeEditable();
      await expect(message).toHaveValue('');
      await expect(composer.getByRole('button', { name: 'Saved destination' })).toHaveText(
        'telegram-team-route',
      );
      await expect(composer.getByText('Cancelled before sending.')).toHaveCount(0);
      await expect(composer.getByRole('group', { name: 'Attachment 1', exact: true })).toHaveCount(
        0,
      );
      await message.fill('Synthetic cancelled keyboard preview');
      await composer.getByRole('button', { name: 'Review message' }).click();
      await composer.getByRole('button', { name: 'Cancel', exact: true }).press('Enter');
      await expect(composer.getByText('Cancelled before sending.')).toBeFocused();
      await page.keyboard.press('Tab');
      await expect(newMessage).toBeFocused();
      await page.keyboard.press('Enter');
      await expect(message).toBeFocused();
      await expect(message).toBeInViewport();
      await expect(message).toHaveValue('');
      await page.keyboard.press('Tab');
      await expect(addAttachment).toBeFocused();
      expect(calls.slice(10)).toMatchObject([
        {
          method: 'POST',
          path: base,
          body: { source_id: 'relay_telegram', route_id: 'telegram-team-route' },
        },
        { method: 'DELETE', path: `${base}/keyboard-delivery` },
      ]);
      expect(boundary.errors).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
    });
  }
}
