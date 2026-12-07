import { expect, test } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';
import { homeSimplificationFixture } from './home-simplification.fixture';

for (const theme of ['dark', 'light']) {
  const dot = theme === 'dark' ? /rgb\(38, 51, 42\) 1px/ : /rgb\(213, 224, 208\) 1px/;
  for (const width of [390, 1440]) {
    for (const state of [
      'crew',
      'empty',
      'near',
      'full',
      'capacity-error',
      'navigation-error',
    ] as const) {
      if (width === 390 && state !== 'crew' && state !== 'empty') continue;
      test(`LOCAL simplified Home ${theme} ${width} ${state} preserves admission and real reply provenance`, async ({
        page,
        baseURL,
      }, info) => {
        await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
        await page.emulateMedia({ reducedMotion: 'reduce' });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
        const local = await homeSimplificationFixture(page, baseURL!, state);
        await page.goto('/agent-manager');
        const input = page.getByLabel('Your task', { exact: true });
        await expect(input).toBeVisible();
        await expect(page.getByText('Default model', { exact: true })).toBeVisible();
        await expect(page.getByRole('button', { name: 'Default model' })).toHaveCount(0);
        if (state === 'empty') {
          await expect(page.locator('.task-home__first-mascot')).toHaveCSS('background-image', dot);
          await expect(
            page.getByRole('button', { name: 'Research a topic', exact: true }),
          ).toBeVisible();
          await expect(page.locator('.task-home__templates button')).toHaveCount(5);
          await expect(page.locator('.task-home__first-mascot .agent-mascot__poster')).toHaveCount(
            1,
          );
          await expect(page.locator('.task-home__first-mascot .agent-mascot__sprite')).toHaveCount(
            0,
          );
          await expect(page.getByRole('button', { name: 'Templates', exact: true })).toHaveCount(0);
          await expect(page.getByRole('region', { name: 'Your crew' })).toHaveCount(0);
          expect(local.previews).toEqual([]);
        } else if (state === 'navigation-error') {
          await expect(page.getByRole('main').getByRole('alert')).toBeVisible();
          await expect(page.locator('[data-first-visit="true"]')).toHaveCount(0);
        } else {
          await expect(page.locator('.task-home__heading .agent-mascot')).toHaveCount(0);
          const cards = page.locator('.task-crew__card');
          await expect(cards).toHaveCount(3);
          await expect(cards.locator('.task-crew__description')).toHaveText([
            'A real recorded reply: 中文 <sample> — synthetic findings.',
          ]);
          await expect(cards.locator('time')).toHaveAttribute('datetime', '2026-11-22T05:55:00Z');
          expect(new Set(local.previews).size).toBe(3);
          await expect(page.locator('.task-home__templates button')).toHaveCount(5);
        }
        if (state === 'near')
          await expect(page.getByText('1 slot left', { exact: true })).toBeVisible();
        if (state === 'full')
          await expect(page.getByText('Environment limit reached', { exact: true })).toBeVisible();
        if (state === 'capacity-error')
          await expect(
            page.getByText('Capacity could not be checked', { exact: true }),
          ).toBeVisible();
        if (state === 'full' || state === 'capacity-error') {
          await expect(page.getByRole('region', { name: 'Sandbox capacity' })).toHaveCount(1);
          await input.fill('Kept until current capacity is confirmed');
          await expect(
            page.getByRole('button', { name: 'Start task', exact: true }),
          ).toBeDisabled();
          await input.press('Control+Enter');
          expect(local.writes).toEqual([]);
        }
        await page.clock.runFor(200);
        await page.evaluate(() => document.fonts.ready);
        await expect(page.locator('.topographic-flow')).toHaveCount(0);
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(
          true,
        );
        await page.screenshot({
          path: info.outputPath(`home-${state}-${theme}-${width}.png`),
          animations: 'disabled',
        });
        if (state === 'crew' || state === 'empty') {
          const starter = page.getByRole('button', { name: 'Write code', exact: true });
          await starter.scrollIntoViewIfNeeded();
          await expect(starter).toBeInViewport({ ratio: 1 });
          if (state === 'crew') {
            const tasks = page.getByRole('region', { name: 'Your crew' }).getByRole('button');
            await tasks.last().scrollIntoViewIfNeeded();
            await expect(tasks.last()).toBeInViewport({ ratio: 1 });
          }
          await page.setViewportSize({ width: width / 2, height: width === 390 ? 422 : 450 });
          await expect
            .poll(() => page.evaluate(() => document.documentElement.scrollWidth))
            .toBeLessThanOrEqual(width / 2);
          const home = page.locator('.task-home');
          expect(await home.evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true);
          await starter.scrollIntoViewIfNeeded();
          await expect(starter).toBeInViewport({ ratio: 1 });
          if (width === 390) {
            const starters = page.locator('.task-home__templates');
            const tracks = await starters.evaluate(
              (node) => getComputedStyle(node).gridTemplateColumns.split(' ').length,
            );
            expect(tracks).toBe(1);
            if (state === 'crew') {
              const titles = page.locator('.task-crew__card strong');
              await expect(titles).toHaveCount(3);
              for (const title of await titles.all()) {
                const lines = await title.evaluate(
                  (node) =>
                    node.getBoundingClientRect().height /
                    parseFloat(getComputedStyle(node).lineHeight),
                );
                expect(lines).toBeLessThanOrEqual(2);
              }
              const last = page.locator('.task-crew__card').last();
              await last.scrollIntoViewIfNeeded();
              await expect(last).toBeInViewport({ ratio: 1 });
              await page.screenshot({ path: info.outputPath(`home-crew-${theme}-zoom-200.png`) });
            } else {
              await page.screenshot({ path: info.outputPath(`home-empty-${theme}-zoom-200.png`) });
            }
          }
          if (state === 'crew') {
            const recent = page
              .getByRole('region', { name: 'Your crew' })
              .getByRole('button', { name: /^Sample task,/ });
            await recent.press('Enter');
            await expect(page).toHaveURL(/\/agents\/agt_contract$/);
          }
        }
        if (state === 'empty') {
          const mascot = page.locator('.task-home__first-mascot');
          await expect(mascot).toHaveCSS('min-height', width === 390 ? '168px' : '188px');
          await expect(mascot.locator('img')).toHaveAttribute('width', '96');
          expect(
            await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth),
          ).toBe(true);
        }
        expect(local.writes).toEqual([]);
        expect(local.boundary.writes).toEqual([]);
        expect(local.boundary.errors).toEqual([]);
        expect(local.boundary.unexpected).toEqual([]);
      });
    }
  }
  for (const width of [320, 390, 720]) {
    test(`LOCAL simplified Home ${theme} ${width} starters preserve keyboard focus and independent draft`, async ({
      page,
      baseURL,
    }) => {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      const local = await homeSimplificationFixture(page, baseURL!);
      await page.goto('/agent-manager');
      const input = page.getByLabel('Your task', { exact: true });
      await input.fill('Independent draft with [brackets]');
      const starters = page.getByRole('group', { name: 'Task templates' });
      const first = starters.getByRole('button', { name: 'Research a topic', exact: true });
      await expect(starters.getByRole('button')).toHaveCount(5);
      await page.getByRole('button', { name: 'Start task' }).focus();
      await page.keyboard.press('Tab');
      await expect(first).toBeFocused();
      await expect(first).not.toHaveCSS('box-shadow', 'none');
      await page.keyboard.press('Enter');
      await expect(page.getByLabel('Topic', { exact: true })).toBeFocused();
      await page.getByRole('button', { name: 'Write a task without a template' }).click();
      await expect(page.getByRole('dialog')).toHaveCount(0);
      await expect(input).toHaveValue('Independent draft with [brackets]');
      await expect(input).toBeFocused();
      expect(local.writes).toEqual([]);
      expect(local.boundary.errors).toEqual([]);
    });
  }
  for (const width of [390, 1440]) {
    test(`LOCAL conversation stage ${theme} ${width} yields to the transcript`, async ({
      page,
      baseURL,
    }, info) => {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      const fixture = new LocalAgentV2();
      try {
        await fixture.route(page, baseURL!);
        const path = '/agents/agt_contract';
        await page.goto(path);
        const stage = page.locator('.conversation-empty');
        await expect(stage.locator(':scope > :first-child')).toHaveCSS('background-image', dot);
        const composer = page.getByRole('textbox', { name: 'Message', exact: true });
        await expect(stage.locator('.agent-mascot__poster')).toHaveAttribute('width', '96');
        await expect(stage.locator('.agent-mascot__sprite')).toHaveCount(0);
        await expect(composer).toBeInViewport();
        await page.evaluate(() => document.fonts.ready);
        await page.screenshot({
          path: info.outputPath(`conversation-empty-${theme}-${width}.png`),
        });
        fixture.append({ type: 'message', role: 'assistant', content: 'The project is ready.' });
        await page.goto(path);
        await expect(page.getByText('The project is ready.', { exact: true })).toBeVisible();
        await expect(stage).toHaveCount(0);
        await expect(composer).toBeInViewport();
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(
          true,
        );
        await page.screenshot({
          path: info.outputPath(`conversation-active-${theme}-${width}.png`),
        });
        expect(fixture.writes).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });
  }
}
