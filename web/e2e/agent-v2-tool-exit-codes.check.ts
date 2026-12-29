import { test, expect } from '@playwright/test';
import { binding, LocalAgentV2 } from './agent-v2.fixture';
import { expectShadow } from './helpers/shadow';

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL replays distinct terminal exit codes at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      const fixture = new LocalAgentV2();
      const commands = [
        { id: 'first', title: 'First command', code: 7 },
        { id: 'second', title: 'Second command', code: 23 },
        { id: 'unknown', title: 'Third command', code: undefined },
      ];
      const output = 'identical command output';
      try {
        await page.setViewportSize({ width, height: 900 });
        await page.emulateMedia({ reducedMotion: 'reduce' });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
        fixture.append({ type: 'turn_started', turn_sequence: 1 });
        for (const { id, title, code } of commands) {
          fixture.append({
            type: 'tool_started',
            call_id: id,
            title,
            kind: 'execute',
            status: 'in_progress',
          });
          fixture.append({
            type: 'tool_updated',
            call_id: id,
            title: null,
            status: 'failed',
            output: { text: output, truncated: false },
          });
          if (code !== undefined)
            fixture.append({ type: 'tool_exit_code_reported', call_id: id, exit_code: code });
        }
        fixture.append({ type: 'turn_completed', turn_sequence: 1 });
        await fixture.route(page, baseURL!);
        await page.route('**/api/v1/agents/agt_contract/files/tree**', (route) =>
          route.fulfill({ json: { path: '', entries: [] } }),
        );
        await page.goto('/agents/agt_contract');
        for (const visit of ['initial', 'reload']) {
          if (visit === 'reload') await page.reload();
          await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
          await page.getByRole('button', { name: /Ran 3 commands/ }).click();
          for (const { title, code } of commands) {
            const tool = page.getByRole('article', { name: `Tool call: ${title}`, exact: true });
            await expect(tool.getByRole('img', { name: 'Failed', exact: true })).toBeVisible();
            const details = tool.getByRole('button', { name: new RegExp(title) });
            await details.click();
            const dialog = page.getByRole('dialog', { name: 'Tool details', exact: true });
            await expect(dialog.getByLabel('Recorded output')).toHaveText(output);
            if (code === undefined) await expect(dialog.getByText(/Exit code/)).toHaveCount(0);
            else await expect(dialog.getByText(`Exit code ${code}`, { exact: true })).toBeVisible();
            await page.keyboard.press('Escape');
            await expect(dialog).toHaveCount(0);
            await expect(details).toBeFocused();
          }
          await page.getByRole('button', { name: 'Terminal output', exact: true }).click();
          const computer = page.getByRole('complementary', { name: 'Agent computer', exact: true });
          await computer.getByRole('tab', { name: 'Operations', exact: true }).click();
          for (const { title, code } of commands) {
            const operation = computer.getByRole('article', {
              name: `Operation: ${title}`,
              exact: true,
            });
            await expect(operation.getByLabel('Operation name')).toHaveText(title);
            await expect(operation.getByLabel('Recorded output')).toHaveText(output);
            await expect(operation.getByText('Failed', { exact: true })).toBeVisible();
            if (code === undefined) await expect(operation.getByText(/Exit code/)).toHaveCount(0);
            else
              await expect(operation.getByText(`Exit code ${code}`, { exact: true })).toBeVisible();
          }
        }
        expect(fixture.writes).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });
  }
}

for (const width of [1440, 390]) {
  test(`LOCAL late tool results leave the adjacent plan in place at ${width}px`, async ({
    page,
    baseURL,
  }) => {
    const fixture = new LocalAgentV2();
    const start = '2026-11-05T14:33:00.000Z';
    fixture.append({ type: 'turn_started', turn_sequence: 1 }, binding);
    fixture.append({ type: 'message', role: 'user', content: 'Check the examples.' });
    fixture.append(
      {
        type: 'tool_started',
        call_id: 'first',
        title: 'First example',
        kind: 'execute',
        status: 'completed',
      },
      null,
      start,
    );
    fixture.append({
      type: 'tool_started',
      call_id: 'second',
      title: 'Second example',
      kind: 'execute',
      status: 'failed',
    });
    fixture.append({
      type: 'plan_set',
      entries: [
        { title: 'Choose the examples', status: 'completed' },
        { title: 'Check the examples', status: 'in_progress' },
      ],
    });
    try {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await fixture.route(page, baseURL!);
      await page.goto('/agents/agt_contract');
      await expect.poll(() => fixture.streams.size).toBe(1);
      const plan = page.getByRole('region', { name: 'Plan', exact: true });
      const progress = plan.getByRole('progressbar', { name: 'Reported plan progress' });
      const disclosure = plan.getByRole('button', { name: 'Hide plan', exact: true });
      const summary = page.getByRole('button', { name: /^Ran 2 commands/ });
      await expect(summary).toHaveAccessibleName('Ran 2 commands · 1 failed');
      await expect(summary).toHaveAttribute('aria-expanded', 'false');
      await expect(summary).toHaveCSS('height', width === 390 ? '62px' : '46px');
      await expect(progress).toHaveAttribute('aria-valuenow', '1');
      await expect(disclosure).toHaveAttribute('aria-expanded', 'true');
      await expect(plan).toBeInViewport();
      const planTop = () => plan.evaluate((element) => element.getBoundingClientRect().top);
      const collapsedTop = await planTop();
      fixture.append(
        { type: 'tool_updated', call_id: 'first', title: null, status: 'completed' },
        null,
        '2026-11-05T14:33:01.200Z',
      );
      await expect(summary).toHaveAccessibleName('Ran 2 commands 1.2s · 1/2 timed · 1 failed');
      await expect
        .poll(async () => Math.abs((await planTop()) - collapsedTop))
        .toBeLessThanOrEqual(1);

      await summary.click();
      const row = page.getByRole('article', { name: 'Tool call: Second example', exact: true });
      const details = row.getByRole('button', { name: /Second example/ });
      await details.focus();
      await page.keyboard.press('Shift+Tab');
      await page.keyboard.press('Tab');
      await expect(details).toBeFocused();
      await expectShadow(details);
      const minimumHeight = width === 390 ? 44 : 40;
      expect((await details.boundingBox())!.height).toBeGreaterThanOrEqual(minimumHeight);
      if (width === 390) {
        const operations = row.getByRole('button', { name: 'View in Operations' });
        expect((await operations.boundingBox())!.height).toBeGreaterThanOrEqual(44);
      }
      const roles = await row.evaluate((element) => {
        const failure = element.querySelector('[role="img"]')!;
        const label = element.querySelector('[title="Second example"]')!;
        const expected = document.createElement('span');
        expected.style.color = 'var(--dsw-alias-state-error-primary)';
        expected.style.borderTopColor = 'var(--dsw-alias-border-l1)';
        expected.style.font = 'var(--dsw-alias-workspace-tool-font)';
        element.append(expected);
        const expectedStyle = getComputedStyle(expected);
        const labelStyle = getComputedStyle(label);
        const actual = {
          failure: getComputedStyle(failure).color === expectedStyle.color,
          border: getComputedStyle(element).borderTopColor === expectedStyle.borderTopColor,
          font:
            labelStyle.fontFamily === expectedStyle.fontFamily &&
            labelStyle.fontSize === expectedStyle.fontSize,
        };
        expected.remove();
        return actual;
      });
      expect(roles).toEqual({ failure: true, border: true, font: true });
      const expandedTop = await planTop();
      await details.press('Enter');
      const dialog = page.getByRole('dialog', { name: 'Tool details', exact: true });
      await expect(dialog).toBeVisible();
      const output = 'Checking the example\n'.repeat(100) + 'Check failed';
      fixture.append({
        type: 'tool_output_reported',
        call_id: 'second',
        output: { text: output, truncated: true },
      });
      fixture.append({ type: 'tool_exit_code_reported', call_id: 'second', exit_code: 7 });
      await expect(dialog.getByLabel('Recorded output')).toContainText('Check failed');
      await expect(dialog.getByText('Output truncated', { exact: true })).toBeVisible();
      await expect(dialog.getByText('Exit code 7', { exact: true })).toBeVisible();
      await page.keyboard.press('Escape');
      await expect(dialog).toHaveCount(0);
      await expect(details).toBeFocused();
      await expect(row).not.toContainText('Check failed');
      await expect(disclosure).toHaveAttribute('aria-expanded', 'true');
      await expect(progress).toHaveAttribute('aria-valuenow', '1');
      await expect(
        plan.getByText('Current step 2: Check the examples', { exact: true }),
      ).toBeVisible();
      await expect
        .poll(async () => Math.abs((await planTop()) - expandedTop))
        .toBeLessThanOrEqual(1);
      expect(fixture.writes).toEqual([]);
    } finally {
      await fixture.close(page);
    }
  });
}
