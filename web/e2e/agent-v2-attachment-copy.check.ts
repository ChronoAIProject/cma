import { expect, test } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';

for (const theme of ['light', 'dark']) {
  test(`LOCAL ${theme}: user message Copy stays flush with the bubble edge`, async ({
    page,
    baseURL,
  }, info) => {
    const fixture = new LocalAgentV2();
    const text = 'Summarize the checklist.';
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
    fixture.append({ type: 'message', role: 'user', content: text });
    fixture.append({ type: 'message', role: 'assistant', content: 'First, confirm the schedule.' });
    fixture.append({ type: 'turn_completed', turn_sequence: 1 });

    try {
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await fixture.route(page, baseURL!);
      const message = page.getByRole('article').filter({ hasText: text });
      const bubble = message.getByText(text, { exact: true });
      const copy = message.getByRole('button', { name: 'Copy content', exact: true });
      const timestamp = message.locator('time');

      for (const width of [1440, 390]) {
        await page.setViewportSize({ width, height: width === 1440 ? 900 : 844 });
        await page.mouse.move(0, 0);
        await page.goto('/agents/agt_contract');
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
        await expect(bubble).toBeInViewport();
        await expect(copy).toBeEnabled();
        await expect(timestamp).toHaveCSS('opacity', '0');
        const restedCopy = (await copy.boundingBox())!;
        const bubbleBox = (await bubble.boundingBox())!;
        expect(restedCopy.x + restedCopy.width - (bubbleBox.x + bubbleBox.width)).toBe(0);
        await page.screenshot({ path: info.outputPath(`copy-${width}-${theme}-rest.png`) });

        await bubble.hover();
        await expect(timestamp).toHaveCSS('opacity', '1');
        const timeBox = (await timestamp.boundingBox())!;
        expect(timeBox.x + timeBox.width).toBeLessThan(restedCopy.x);
        expect(await copy.boundingBox()).toEqual(restedCopy);
        await page.screenshot({ path: info.outputPath(`copy-${width}-${theme}-hover.png`) });

        await page.mouse.move(0, 0);
        await expect(timestamp).toHaveCSS('opacity', '0');
        await copy.focus();
        await page.keyboard.press('Shift+Tab');
        await expect(copy).not.toBeFocused();
        await page.keyboard.press('Tab');
        await expect(copy).toBeFocused();
        await expect(timestamp).toHaveCSS('opacity', '1');
        expect(await copy.boundingBox()).toEqual(restedCopy);
      }
    } finally {
      await fixture.close(page);
    }
  });

  test(`LOCAL ${theme}: copy an attachment caption before and after reload`, async ({
    page,
    baseURL,
  }, info) => {
    const fixture = new LocalAgentV2();
    fixture.holdInput = true;
    const caption = 'Review the attached notes.';
    const name = 'notes.txt';
    const id = `att_${'a'.repeat(64)}`;
    const path = `/home/attachments/agt_contract/${id}/${name}`;
    const buffer = Buffer.from('Local attachment note.');
    try {
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.setViewportSize({ width: 390, height: 844 });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await fixture.route(page, baseURL!);
      await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
      await page.route('**/api/v1/agents/agt_contract/attachments?*', (route) =>
        route.fulfill({
          status: 201,
          json: {
            id,
            agent_id: 'agt_contract',
            name,
            path,
            size_bytes: buffer.length,
            media_type: 'text/plain',
            sha256: 'c'.repeat(64),
          },
        }),
      );
      await page.goto('/agents/agt_contract');
      const field = page.getByRole('textbox', { name: 'Message', exact: true });
      const send = page.getByRole('button', { name: 'Send message', exact: true });
      await expect(page.getByRole('button', { name: 'Attach files' })).toBeEnabled();
      await field.fill(caption);
      await page
        .locator('input[type="file"]')
        .setInputFiles({ name, mimeType: 'text/plain', buffer });
      await expect(send).toBeEnabled();
      await send.click();
      await expect.poll(() => fixture.writes.length).toBe(1);
      const input = fixture.writes[0]!.body.input;
      expect(input).toEqual(expect.stringContaining(path));

      const message = page.locator('.message--user').filter({ hasText: caption });
      const copyButton = message.getByRole('button', { name: 'Copy content', exact: true });
      async function expectCaptionOnClipboard() {
        await page.evaluate(() => navigator.clipboard.writeText('previous clipboard'));
        await copyButton.click();
        await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toBe(caption);
        await expect(copyButton).toHaveAttribute('title', 'Copied');
      }
      await expect(message).toContainText('Sending…');
      await expect(message.getByRole('list', { name: 'Attached files' })).toContainText(name);
      await expectCaptionOnClipboard();

      fixture.acceptInput();
      fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
      fixture.append({ type: 'message', role: 'user', content: input });
      fixture.append({ type: 'turn_completed', turn_sequence: 1 });
      await expect(message).toHaveAttribute('data-message-key', /^message:/);
      await page.reload();
      await expect(message).toHaveAttribute('data-message-key', /^message:/);
      await expect(message.getByRole('list', { name: 'Attached files' })).toContainText(name);
      await expect(page.locator('body[data-ds-dark-theme]')).toHaveCount(theme === 'dark' ? 1 : 0);
      for (const width of [390, 1600]) {
        await page.setViewportSize({ width, height: width === 390 ? 844 : 1000 });
        await expectCaptionOnClipboard();
        await expect(message).toBeInViewport();
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(
          true,
        );
        await page.screenshot({
          path: info.outputPath(`attachment-copy-${theme}-${String(width)}.png`),
          animations: 'disabled',
        });
      }
      expect(fixture.writes).toHaveLength(1);
      expect(fixture.boundary.unexpected).toEqual([]);
      expect(fixture.boundary.errors).toEqual([]);
      expect(fixture.errors).toEqual([]);
    } finally {
      await fixture.close(page);
    }
  });
}
