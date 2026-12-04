import { expect, test } from '@playwright/test';
import { LocalAgentV2, binding } from './agent-v2.fixture';

const names = ['甲.txt', '乙.txt'];
const storedName = '_.txt';
const agent = 'agt_contract';
const ids = [`att_${'a'.repeat(64)}`, `att_${'b'.repeat(64)}`];
const paths = ids.map((id) => `/home/attachments/${agent}/${id}/${storedName}`);
const message = 'Compare the two attached files.';

for (const theme of ['light', 'dark']) {
  for (const width of [390, 1600]) {
    test(`LOCAL ${theme} ${width}px: distinct attachment names survive immediate reload without a duplicate message`, async ({
      page,
      baseURL,
    }, info) => {
      const fixture = new LocalAgentV2();
      let releaseActivity!: () => void;
      const activity = new Promise<void>((resolve) => {
        releaseActivity = resolve;
      });
      try {
        await page.setViewportSize({ width, height: width === 390 ? 844 : 1000 });
        await page.emulateMedia({ reducedMotion: 'reduce' });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
        await fixture.route(page, baseURL!);
        const uploadedNames: string[] = [];
        await page.route(`**/api/v1/agents/${agent}/attachments?*`, async (route) => {
          const request = route.request();
          const name = new URL(request.url()).searchParams.get('name') ?? '';
          const index = names.indexOf(name);
          if (index === -1) throw new Error('Unexpected attachment name');
          uploadedNames.push(name);
          await route.fulfill({
            status: 201,
            json: {
              id: ids[index],
              agent_id: agent,
              name: storedName,
              path: paths[index],
              size_bytes: request.postDataBuffer()!.byteLength,
              media_type: 'text/plain',
              sha256: 'c'.repeat(64),
            },
          });
        });

        await page.goto(`/agents/${agent}`);
        const field = page.getByRole('textbox', { name: 'Message', exact: true });
        const draft = page.getByRole('list', { name: 'Attachments', exact: true });
        const send = page.getByRole('button', { name: 'Send message', exact: true });
        await field.fill(message);
        await page.getByLabel('Choose attachments', { exact: true }).setInputFiles(
          names.map((name, index) => ({
            name,
            mimeType: 'text/plain',
            buffer: Buffer.from(`Attachment ${index + 1}`),
          })),
        );
        await expect(send).toBeEnabled();
        for (const name of names)
          await expect(draft.getByText(name, { exact: true })).toBeVisible();
        await page.reload();
        await expect(field).toHaveValue(message);
        await expect(send).toBeEnabled();
        for (const name of names)
          await expect(draft.getByText(name, { exact: true })).toBeVisible();
        expect(uploadedNames.sort()).toEqual([...names].sort());
        await page.screenshot({ path: info.outputPath('draft.png'), animations: 'disabled' });

        await send.click();
        await expect.poll(() => fixture.writes.length).toBe(1);
        await expect(field).toHaveValue('');
        await expect(page.locator('.message__delivery')).toHaveText('Sent');
        const input = fixture.writes[0]!.body.input as string;
        const sent = page.getByRole('list', { name: 'Attached files', exact: true });
        await expect(sent.getByRole('listitem')).toHaveCount(2);
        for (const [index, name] of names.entries()) {
          const entry = sent.getByRole('listitem').filter({ hasText: name });
          await expect(entry).toBeVisible();
          await expect(entry).toHaveAttribute('title', paths[index]!);
        }
        await page.route(`**/api/v2/agents/${agent}/events/snapshot?*`, async (route) => {
          await activity;
          await route.fallback();
        });
        await page.route(
          `**/api/v1/agents/${agent}/transcript`,
          async (route) => {
            fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
            fixture.append({ type: 'message', role: 'user', content: input });
            fixture.append({ type: 'turn_completed', turn_sequence: 1 });
            await route.fulfill({
              json: {
                agent_id: agent,
                through_seq: 3,
                turns: [
                  {
                    turn_sequence: 1,
                    started_at: fixture.started,
                    owner_message: input,
                    agent_messages: [],
                    messages: [
                      {
                        sequence: 2,
                        role: 'user',
                        content: input,
                        appended_at: fixture.started,
                        command_id: binding.command_id,
                      },
                    ],
                    outcome: { type: 'completed', at: fixture.started },
                  },
                ],
              },
            });
          },
          { times: 1 },
        );
        await page.reload();
        const loading = page
          .getByRole('main')
          .getByText('Loading conversation activity.', { exact: true });
        await expect(loading).toBeVisible();
        await expect(page.locator('[data-live-announcer] [aria-live="polite"]')).toContainText(
          'Loading conversation activity.',
        );
        const bubbles = page.locator('.message--user').filter({ hasText: message });
        await expect(page.locator('[data-message-key="message:event:2"]')).toContainText(message);
        await expect(bubbles).toHaveCount(1);
        await expect(sent).toHaveCount(1);
        await expect(sent.getByRole('listitem')).toHaveCount(2);
        for (const name of names) await expect(sent.getByText(name, { exact: true })).toBeVisible();

        releaseActivity();
        await expect(loading).toHaveCount(0);
        await expect(bubbles).toHaveCount(1);
        await expect(sent).toHaveCount(1);
        await expect(sent.getByRole('listitem')).toHaveCount(2);
        for (const name of names) await expect(sent.getByText(name, { exact: true })).toBeVisible();
        await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(
          theme === 'dark' ? 1 : 0,
        );
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(
          true,
        );
        await page.screenshot({ path: info.outputPath('sent.png'), animations: 'disabled' });
        expect(fixture.writes).toHaveLength(1);
        expect(fixture.errors).toEqual([]);
      } finally {
        releaseActivity();
        await fixture.close(page);
      }
    });
  }
}
