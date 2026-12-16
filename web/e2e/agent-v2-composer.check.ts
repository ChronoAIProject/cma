import { test, expect } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';
import { registerAgentComposerLayoutCases } from './agent-v2-composer-layout.cases';
import { registerAgentComposerAttachmentCases } from './agent-v2-composer-attachments.cases';
import { registerAgentComposerStopCases } from './agent-v2-composer-stop.cases';

for (const theme of ['light', 'dark']) {
  test(`LOCAL ${theme}: queue ordinary input during an active response without steering it`, async ({
    page,
    baseURL,
  }, info) => {
    const fixture = new LocalAgentV2();
    fixture.queued.enabled = true;
    try {
      await page.setViewportSize({ width: 390, height: 844 });
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await fixture.route(page, baseURL!);
      await page.goto('/agents/agt_contract');
      const field = page.getByRole('textbox', { name: 'Message', exact: true });
      const queue = page.getByRole('button', { name: 'Queue message', exact: true });
      const stop = page.getByRole('button', { name: 'Stop response', exact: true });
      const stopScope = 'Running Sandbox commands may continue.';
      await expect(page.getByRole('button', { name: 'Send message', exact: true })).toBeVisible();
      await expect.poll(() => fixture.streams.size).toBe(1);
      await expect(field).toHaveValue('');
      fixture.append(
        { type: 'turn_started', turn_sequence: 1 },
        { response_id: 'resp_active', command_id: 'cmd_active', turn_sequence: 1 },
      );
      await expect(queue).toHaveCount(0);
      await expect(stop).toBeEnabled();
      const darkBody = page.locator('body[data-ds-dark-theme]');
      await expect(darkBody).toHaveCount(theme === 'dark' ? 1 : 0);
      for (const width of [390, 1600, 320]) {
        await page.setViewportSize({ width, height: width === 1600 ? 1000 : 844 });
        await expect(stop).toBeEnabled();
        // Finish the frame's resize measurement and column transition before
        // comparing the controls at this viewport width.
        await page.locator('.frame').evaluate(async (frame) => {
          await document.fonts.ready;
          await new Promise<void>((resolve) => {
            requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
          });
          await Promise.all(frame.getAnimations().map((animation) => animation.finished));
        });
        await expect(field).toHaveAttribute('placeholder', /follow-up.*queued/);
        await field.focus();
        await page.getByRole('button', { name: 'Steering mode: Queue' }).click();
        const modes = page.getByRole('menu', { name: 'Steering mode' });
        await expect(modes).toBeInViewport({ ratio: 1 });
        await page.getByRole('menuitemradio', { name: /Interrupt/ }).click();
        await expect(field).toHaveAttribute('placeholder', 'Interrupt with a new message');
        await page.getByRole('button', { name: 'Steering mode: Interrupt' }).click();
        await expect(modes).toBeInViewport({ ratio: 1 });
        await page.getByRole('menuitemradio', { name: /Queue/ }).click();
        await expect(field).toHaveAttribute('placeholder', /follow-up.*queued/);
        await page.screenshot({
          path: info.outputPath(`follow-up-placeholder-${theme}-${width}.png`),
          animations: 'disabled',
        });
        const { visible, required } = await field.evaluate((node: HTMLTextAreaElement) => {
          // Measure native wrapping with the placeholder as textarea content.
          const measure = node.cloneNode() as HTMLTextAreaElement;
          measure.removeAttribute('id');
          measure.value = node.placeholder;
          Object.assign(measure.style, {
            position: 'absolute',
            visibility: 'hidden',
            width: getComputedStyle(node).width,
            height: '0',
            minHeight: '0',
            overflow: 'hidden',
          });
          node.after(measure);
          const required = measure.scrollHeight;
          measure.remove();
          return { visible: node.clientHeight, required };
        });
        expect
          .soft(visible, `Follow-up placeholder at ${width}px in ${theme}`)
          .toBeGreaterThanOrEqual(required);
        const stopBox = await stop.boundingBox();
        await stop.focus();
        await expect(stop).toHaveAccessibleDescription(stopScope);
        await expect(stop).toHaveAttribute('title', `Stop response. ${stopScope}`);
        await field.focus();
        await expect(stop).toHaveAccessibleDescription(`Esc to stop ${stopScope}`);
        await expect(stop).toHaveAttribute('title', `Stop response (Esc). ${stopScope}`);
        await field.fill('Continue with this after the active response');
        await expect(field).toHaveValue('Continue with this after the active response');
        await expect(queue).toBeEnabled();
        expect(await queue.boundingBox()).toEqual(stopBox);
        await expect(stop).toHaveCount(0);
        await expect(page.getByText(stopScope, { exact: true })).toHaveCount(0);
        await expect
          .poll(() =>
            queue.evaluate((element) => {
              const box = element.getBoundingClientRect();
              return (
                box.left >= 0 &&
                box.right <= innerWidth &&
                box.top >= 0 &&
                box.bottom <= innerHeight
              );
            }),
          )
          .toBe(true);
        await page.screenshot({
          path: info.outputPath(`queued-composer-${theme}-${width}.png`),
          animations: 'disabled',
        });
        await field.fill('');
      }
      for (const viewport of [
        { width: 390, height: 844 },
        { width: 195, height: 422 },
      ]) {
        await page.setViewportSize(viewport);
        await field.focus();
        await expect(page.getByRole('button', { name: 'More Agent actions' })).toBeInViewport({
          ratio: 1,
        });
        let previousRow = 0;
        for (const name of [
          'Attach files',
          /^Model and reasoning effort:/,
          'Permission mode',
          'Context usage',
          'Turn token usage',
          /^Steering mode:/,
          'Stop response',
        ]) {
          await page.keyboard.press('Tab');
          const control = page.getByRole('button', { name });
          await expect(control).toBeFocused();
          await expect(control).toBeInViewport({ ratio: 1 });
          const row = await control.evaluate((element) => {
            const bounds = element.getBoundingClientRect();
            const scroller = element.closest('.agent-surface__input');
            return bounds.top + bounds.height / 2 + (scroller?.scrollTop ?? 0);
          });
          expect(row).toBeGreaterThanOrEqual(previousRow);
          previousRow = row;
        }
      }
      await page.setViewportSize({ width: 390, height: 844 });
      await field.fill('Continue with this after the active response');
      await expect(queue).toBeEnabled();
      expect(fixture.writes).toHaveLength(0);
      await field.press('Enter');
      await expect(field).toHaveValue('');
      await expect(
        page.getByRole('button', { name: 'Remove queued message 1', exact: true }),
      ).toBeEnabled();
      expect(fixture.writes).toHaveLength(1);
      expect(fixture.writes[0]!.path).toBe('/api/v2/agents/agt_contract/responses');
      expect(fixture.writes[0]!.body).toEqual({
        input: 'Continue with this after the active response',
        stream: true,
      });
      await expect(page.getByRole('status').filter({ hasText: /^Working$/ })).toBeVisible();
      await expect(stop).toBeEnabled();
      fixture.append({
        type: 'tool_started',
        call_id: 'ongoing',
        title: 'Continue original work',
        kind: 'execute',
        status: 'running',
      });
      fixture.append({
        type: 'tool_updated',
        call_id: 'ongoing',
        title: null,
        status: 'running',
        output: { text: 'Recorded command output', truncated: false },
      });
      await expect(page.getByLabel('Latest recorded output')).toHaveText('Recorded command output');
      const activity = page.getByRole('button', { name: 'View activity', exact: true });
      await page.setViewportSize({ width: 195, height: 422 });
      const transcript = page.locator('.agent-surface__conversation');
      await expect
        .poll(() => transcript.evaluate((element) => element.clientHeight))
        .toBeGreaterThanOrEqual(64);
      for (const control of [activity, field, stop]) {
        await expect(control).toBeInViewport({ ratio: 1 });
      }
      // Let the transcript's resize observer settle before tabbing through history.
      await page.evaluate(
        () =>
          new Promise<void>((resolve) =>
            requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
          ),
      );
      await page.getByRole('button', { name: 'More Agent actions' }).focus();
      for (const control of [
        transcript.getByRole('button', { name: /Continue original work/ }),
        transcript.getByRole('button', { name: 'View in Operations' }),
        activity,
      ]) {
        await page.keyboard.press('Tab');
        await expect(control).toBeFocused();
        await expect(control).toBeInViewport({ ratio: 1 });
      }
      const remove = page.getByRole('button', { name: 'Remove queued message 1', exact: true });
      await remove.focus();
      await expect(remove).toBeInViewport({ ratio: 1 });
      await page.setViewportSize({ width: 390, height: 844 });
      await activity.click();
      await expect(page.locator('.thinking__activity')).toContainText('Continue original work');
      await field.fill('Keep this next draft');
      await page.getByRole('button', { name: 'Remove queued message 1', exact: true }).click();
      await expect(
        page.getByRole('button', { name: 'Remove queued message 1', exact: true }),
      ).toHaveCount(0);
      await expect(field).toHaveValue('Keep this next draft');
      await expect(queue).toBeEnabled();
      await expect(stop).toHaveCount(0);
      expect(fixture.writes.filter((write) => write.path.endsWith('/controls'))).toEqual([]);
      expect(fixture.boundary.writes).toEqual([]);
      expect(fixture.boundary.unexpected).toEqual([]);
      expect(fixture.boundary.errors).toEqual([]);
      expect(fixture.errors).toEqual([]);

      fixture.append({ type: 'tool_updated', call_id: 'ongoing', title: null, status: 'failed' });
      fixture.append({ type: 'message', role: 'assistant', content: 'The command failed.' });
      fixture.append({ type: 'turn_completed', turn_sequence: 1 });
      await page.setViewportSize({ width: 195, height: 422 });
      const failedSummary = transcript.getByRole('button', {
        name: 'Ran 1 command <0.1s · 1 failed',
        exact: true,
      });
      await failedSummary.focus();
      await expect(failedSummary).toBeFocused();
      await failedSummary.scrollIntoViewIfNeeded();
      await expect(failedSummary).toBeInViewport({ ratio: 1 });

      const actions = transcript.getByRole('group', { name: 'Message actions', exact: true });
      const copy = actions.getByRole('button', { name: 'Copy content', exact: true });
      const helpful = actions.getByRole('button', { name: 'Helpful', exact: true });
      const improve = actions.getByRole('button', { name: 'Needs improvement', exact: true });
      await expect(improve).toBeEnabled();
      await copy.scrollIntoViewIfNeeded();
      await copy.focus();
      await page.keyboard.press('Tab');
      await expect(helpful).toBeFocused();
      await page.keyboard.press('Tab');
      await expect(improve).toBeFocused();
      await expect
        .poll(() => transcript.evaluate((element) => element.scrollWidth - element.clientWidth))
        .toBe(0);
      await expect(improve).toBeInViewport({ ratio: 1 });
      for (const control of [improve, helpful, copy, failedSummary]) {
        await control.focus();
        await control.scrollIntoViewIfNeeded();
        await expect(control).toHaveCSS('outline-width', '2px');
        await expect(control).toHaveCSS('outline-offset', '-4px');
        await expect(control).toHaveCSS('box-shadow', 'none');
        expect(
          await control.evaluate((node) => {
            const button = node.getBoundingClientRect();
            const port = node.closest('.agent-surface__conversation')!.getBoundingClientRect();
            const inset = 4;
            return (
              button.left + inset >= port.left &&
              button.right - inset <= port.right &&
              button.top + inset >= port.top &&
              button.bottom - inset <= port.bottom
            );
          }),
        ).toBe(true);
      }
      expect(
        await failedSummary.evaluate((button) => {
          const bounds = button.getBoundingClientRect();
          const inset = -parseFloat(getComputedStyle(button).outlineOffset);
          const range = document.createRange();
          const labels = button.querySelectorAll(':scope > span:not([aria-hidden])');
          return Array.from(labels, (label) => {
            range.selectNodeContents(label);
            return Array.from(range.getClientRects()).every(
              (line) => line.left >= bounds.left + inset && line.right <= bounds.right - inset,
            );
          });
        }),
      ).toEqual([true, true, true]);
      await page.screenshot({ path: info.outputPath('failed-summary-focus.png') });
    } finally {
      await fixture.close(page);
    }
  });
}

registerAgentComposerLayoutCases();
registerAgentComposerAttachmentCases();
registerAgentComposerStopCases();
