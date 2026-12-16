import { expect, test } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';

const notice = 'Partial reply · The beginning may be missing.';
const waiting = 'Live reply may be incomplete. Waiting for recorded output.';
const prefix = '```javascript\nfunction example() {\n';
const codeTail = '    const label = "你好 λ";\n    return label;\n}\n';
const suffix = `${codeTail}\`\`\`\n\n9. Review the result.`;
const code = `function example() {\n${codeTail}`;

for (const viewport of [
  { width: 1440, height: 900 },
  { width: 390, height: 844 },
]) {
  for (const theme of ['light', 'dark'] as const) {
    for (const recovery of ['reload', 'reconnect'] as const) {
      test(`LOCAL partial reply after ${recovery} at ${viewport.width}px in ${theme}`, async ({
        page,
        baseURL,
      }, info) => {
        const fixture = new LocalAgentV2();
        fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
        fixture.append({ type: 'message', role: 'user', content: 'Show a Unicode code example.' });
        try {
          await page.setViewportSize(viewport);
          await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
          await page.addInitScript((mode) => localStorage.setItem('cma:appearance', mode), theme);
          await fixture.route(page, baseURL!);
          await page.goto('/agents/agt_contract');
          await expect.poll(() => fixture.streams.size).toBe(1);
          if (recovery === 'reload') {
            fixture.live('text_delta', prefix);
            await expect(page.locator('.message--assistant pre code')).toHaveText(
              'function example() {',
            );
            await page.reload();
          } else {
            const original = [...fixture.streams][0];
            fixture.endTails();
            await expect.poll(() => fixture.streams.has(original!)).toBe(false);
          }
          await expect.poll(() => fixture.streams.size).toBe(1);
          fixture.gap(1, 'reconnected');
          await expect(page.getByText(notice, { exact: true })).toHaveCount(0);
          fixture.live('text_delta', suffix);

          const reply = page.locator('.message--assistant');
          const waitingStatus = page
            .locator('.message-stream__live-recovery-slot')
            .getByText(waiting, { exact: true });
          await expect(reply).toHaveCount(0);
          await expect(waitingStatus).toHaveCount(0);
          await expect(page.getByText('const label', { exact: false })).toHaveCount(0);
          const caret = reply.locator('[data-streaming-caret]');
          await page.screenshot({ path: info.outputPath('partial.png'), animations: 'disabled' });

          fixture.append({ type: 'message', role: 'assistant', content: prefix + suffix });
          fixture.append({ type: 'turn_completed', turn_sequence: 1 });
          const expectRecorded = async () => {
            await expect(reply).toHaveCount(1);
            await expect(reply.locator('pre code')).toHaveCount(1);
            expect(await reply.locator('pre code').textContent()).toBe(code);
            await expect(reply.locator('ol')).toHaveAttribute('start', '9');
            await expect(reply.getByText(notice, { exact: true })).toHaveCount(0);
            await expect(waitingStatus).toHaveCount(0);
            await expect(caret).toHaveCount(0);
          };
          await expectRecorded();
          await page.screenshot({ path: info.outputPath('recorded.png'), animations: 'disabled' });

          await page.reload();
          await expectRecorded();
          expect(fixture.writes).toEqual([]);
          expect(fixture.boundary.unexpected).toEqual([]);
          expect(fixture.boundary.errors).toEqual([]);
          expect(fixture.errors).toEqual([]);
        } finally {
          await fixture.close(page);
        }
      });
    }
  }
}

for (const theme of ['light', 'dark'] as const) {
  test(`LOCAL reply recovery evidence and command settlement at 1440 in ${theme}`, async ({
    page,
    baseURL,
  }, info) => {
    const fixture = new LocalAgentV2();
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
    fixture.append({ type: 'message', role: 'user', content: 'Check the sample output.' });
    fixture.append({
      type: 'tool_started',
      call_id: 'review',
      title: 'Check sample',
      kind: 'execute',
      status: 'running',
    });
    try {
      await page.setViewportSize({ width: 1440, height: 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((mode) => localStorage.setItem('cma:appearance', mode), theme);
      await fixture.route(page, baseURL!);
      await page.goto('/agents/agt_contract');
      await expect.poll(() => fixture.streams.size).toBe(1);
      const entry = page.getByRole('button', { name: 'View activity' });
      await entry.click();
      const panel = page.getByRole('dialog', { name: 'Activity' });
      const command = panel.getByRole('article', { name: 'Command 1' });
      const details = command.getByRole('button', { name: /^Command 1 / });
      await details.click();
      await expect(details).toHaveAttribute('aria-expanded', 'true');

      const slot = page.locator('.message-stream__live-recovery-slot');
      const warning = slot.getByText(waiting, { exact: true });
      fixture.live('reasoning_summary_delta', 'Checking the result.');
      fixture.gap(1, 'reconnected');
      fixture.append({
        type: 'tool_updated',
        call_id: 'review',
        title: null,
        status: 'running',
        output: { text: 'Sample checked.', truncated: false },
      });
      await expect(command.getByLabel('Recorded output')).toHaveText('Sample checked.');
      await expect(page.getByText(notice, { exact: true })).toHaveCount(0);
      await expect(warning).toHaveCount(0);
      await expect(page.getByText('The sample is ready.', { exact: true })).toHaveCount(0);
      const commandTop = (await command.boundingBox())!.y;
      await page.screenshot({ path: info.outputPath('01-command-open.png') });

      fixture.append({ type: 'tool_updated', call_id: 'review', title: null, status: 'completed' });
      await expect(command.getByText('Completed', { exact: true })).toBeVisible();
      await expect(details).toHaveAttribute('aria-expanded', 'true');
      await expect(details).toBeFocused();
      await expect(command.getByLabel('Recorded output')).toHaveText('Sample checked.');
      expect((await command.boundingBox())!.y).toBe(commandTop);
      await expect(page.getByText('Duration unavailable', { exact: true })).toHaveCount(0);
      await page.screenshot({ path: info.outputPath('02-command-completed.png') });

      fixture.live('text_delta', 'The sample is ready.');
      await expect(warning).toBeVisible();
      await expect(page.getByText('The sample is ready.', { exact: true })).toHaveCount(0);
      await page.screenshot({ path: info.outputPath('03-proven-gap.png') });
      fixture.append({ type: 'message', role: 'assistant', content: 'The sample is ready.' });
      fixture.append({ type: 'turn_completed', turn_sequence: 1 });
      await expect(page.getByText('The sample is ready.', { exact: true })).toBeVisible();
      await expect(warning).toHaveCount(0);
      await expect(details).toHaveAttribute('aria-expanded', 'true');
      await page.keyboard.press('Escape');
      await expect(entry).toBeFocused();
      await page.screenshot({ path: info.outputPath('04-recorded.png') });
    } finally {
      await fixture.close(page);
    }
  });
}
