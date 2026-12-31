import { expect, test, type Locator } from '@playwright/test';
import { LocalAgentV2 } from './agent-v2.fixture';
import { expectActivityFocusRing, homeSimplificationFixture } from './home-simplification.fixture';

async function tabTo(control: Locator) {
  const keyboard = control.page().keyboard;
  for (let step = 0; step < 30; step += 1) {
    if (await control.evaluate((node) => node.matches(':focus-visible'))) return;
    await keyboard.press('Tab');
  }
  await expect(control.and(control.page().locator(':focus-visible'))).toBeFocused();
}

function addActiveConversation(fixture: LocalAgentV2) {
  fixture.append({ type: 'turn_started', turn_sequence: 1 });
  fixture.append({ type: 'message', role: 'user', content: 'Prepare the project.' });
  fixture.append({ type: 'message', role: 'assistant', content: 'The project is ready.' });
  fixture.append({
    type: 'tool_started',
    call_id: 'compact_tool',
    title: 'Check the project',
    kind: 'execute',
    status: 'in_progress',
  });
}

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
          await expect(page.getByRole('button', { name: 'Research', exact: true })).toBeVisible();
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
        if (state === 'crew' || state === 'empty') {
          await expect(page.getByRole('link', { name: 'Help starting a task' })).toHaveCount(0);
          await expect(
            page.getByRole('button', { name: 'Research', exact: true }),
          ).toHaveAccessibleDescription('Sources & summary');
          const composer = (await page.locator('.task-home__composer').boundingBox())!;
          const intro = (await page.locator('.task-home__intro').boundingBox())!;
          expect(composer.y - intro.y - intro.height).toBe(width === 390 ? 16 : 22);
        }
        await expect(page.locator('.topographic-flow')).toHaveCount(0);
        expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(
          true,
        );
        await page.screenshot({
          path: info.outputPath(`home-${state}-${theme}-${width}.png`),
          animations: 'disabled',
        });
        if (state === 'crew' || state === 'empty') {
          const starter = page.getByRole('button', { name: 'Code', exact: true });
          await starter.scrollIntoViewIfNeeded();
          await expect(starter).toBeInViewport({ ratio: 1 });
          if (state === 'crew') {
            const tasks = page.getByRole('region', { name: 'Your crew' }).getByRole('button');
            await tasks.last().evaluate((node) => node.scrollIntoView({ block: 'center' }));
            await expect(tasks.last()).toBeInViewport({ ratio: 1 });
          }
          await page.setViewportSize({ width: width / 2, height: width === 390 ? 422 : 450 });
          if (state === 'empty' && width === 1440) {
            await page.reload();
            await expect(input).toBeVisible();
            await page.evaluate(() => document.fonts.ready);
            await tabTo(input);
            const panel = page.locator('.task-home__composer');
            await expect(panel).toBeInViewport({ ratio: 1 });
            const bounds = (await panel.boundingBox())!;
            expect(bounds.y + bounds.height).toBeLessThanOrEqual(446);
            await page.screenshot({ path: info.outputPath(`first-visit-${theme}-tab-200.png`) });
          }
          await expect
            .poll(() => page.evaluate(() => document.documentElement.scrollWidth))
            .toBeLessThanOrEqual(width / 2);
          const home = page.locator('.task-home');
          expect(await home.evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true);
          await starter.scrollIntoViewIfNeeded();
          await expect(starter).toBeInViewport({ ratio: 1 });
          const tracks = await page
            .locator('.task-home__templates')
            .evaluate((node) => getComputedStyle(node).gridTemplateColumns.split(' ').length);
          if (width === 390) {
            expect(tracks).toBe(1);
            expect(
              await starter.evaluate((button) => {
                const title = [...button.childNodes].find((node) => node.textContent === 'Code');
                if (!title) throw new Error('Expected a visible Code starter title');
                const text = document.createRange();
                text.selectNodeContents(title);
                return text.getClientRects().length;
              }),
            ).toBe(1);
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
              const firstRow = page.locator('.task-crew__card').first();
              await firstRow.focus();
              await page.keyboard.press('Tab');
              const middle = page.locator('.task-crew__card').nth(1);
              await expect(middle).toBeFocused();
              await expect
                .poll(
                  async () =>
                    (await middle.boundingBox())!.y + (await middle.boundingBox())!.height,
                )
                .toBeLessThanOrEqual(418);
              await last.evaluate((node) => node.scrollIntoView({ block: 'center' }));
              await expect(last).toBeInViewport({ ratio: 1 });
              await page.screenshot({ path: info.outputPath(`home-crew-${theme}-zoom-200.png`) });
            } else {
              await page.screenshot({ path: info.outputPath(`home-empty-${theme}-zoom-200.png`) });
            }
          } else expect(tracks).toBeLessThan(5);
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
      const first = starters.getByRole('button', { name: 'Research', exact: true });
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
  for (const width of [195, 390, 720, 1440]) {
    test(`LOCAL conversation stage ${theme} ${width} yields to the transcript`, async ({
      page,
      baseURL,
    }, info) => {
      await page.setViewportSize({
        width,
        height: { 195: 422, 390: 844, 720: 450, 1440: 900 }[width]!,
      });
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
        const poster = stage.locator('.agent-mascot__poster');
        await expect(poster).toHaveAttribute('width', '96');
        await expect(stage.locator('.agent-mascot__sprite')).toHaveCount(0);
        await page.evaluate(() => document.fonts.ready);
        if (width === 195) {
          await expect(stage.locator('.conversation-empty__message')).toBeInViewport({ ratio: 1 });
          await expect(composer).toBeFocused();
          const toolbar = (await page.locator('.agent-toolbar__status').boundingBox())!;
          const history = (await page.locator('.agent-surface__conversation').boundingBox())!;
          expect(toolbar.y + toolbar.height).toBeLessThanOrEqual(history.y);
        } else await expect(poster).toBeInViewport({ ratio: 1 });
        if (width === 720)
          await expect(stage.locator(':scope > :first-child')).toBeInViewport({ ratio: 1 });
        await expect(composer).toBeInViewport({ ratio: 1 });
        const draftBox = await composer.boundingBox();
        expect(await composer.evaluate((field) => field.scrollHeight - field.clientHeight)).toBe(0);
        await page.screenshot({
          path: info.outputPath(`conversation-empty-${theme}-${width}.png`),
        });
        if (width === 195) {
          await poster.scrollIntoViewIfNeeded();
          await expect(poster).toBeInViewport({ ratio: 1 });
          await expect(composer).toBeInViewport({ ratio: 1 });
          await page.screenshot({
            path: info.outputPath(`conversation-stage-${theme}-${width}.png`),
          });
          await page.keyboard.press('Tab');
          const attach = page.getByRole('button', { name: 'Attach files', exact: true });
          await expect(attach).toBeFocused();
          await expect(attach).toBeInViewport({ ratio: 1 });
        }
        fixture.append({ type: 'message', role: 'assistant', content: 'The project is ready.' });
        await page.goto(path);
        await expect(page.getByText('The project is ready.', { exact: true })).toBeVisible();
        await expect(page.getByText('The project is ready.', { exact: true })).toBeInViewport();
        await expect(stage).toHaveCount(0);
        await expect(composer).toBeInViewport({ ratio: 1 });
        expect(await composer.boundingBox()).toEqual(draftBox);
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

for (const theme of ['dark', 'light']) {
  for (const width of [195, 720]) {
    test(`LOCAL Larger conversation stage ${theme} ${width} fits on entry`, async ({
      page,
      baseURL,
    }) => {
      if (!baseURL) throw new Error('The stage fixture requires a preview URL');
      await page.setViewportSize({ width, height: width === 195 ? 422 : 450 });
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.addInitScript((value) => {
        localStorage.setItem('cma:appearance', value);
        localStorage.setItem('cma:system-text-size', 'large');
      }, theme);
      const fixture = new LocalAgentV2();
      try {
        await fixture.route(page, baseURL);
        await page.goto('/agents/agt_contract');
        const stage = page.locator('.conversation-empty');
        const panel = stage.locator(':scope > :first-child');
        const poster = stage.locator('.agent-mascot__poster');
        const composer = page.getByRole('textbox', { name: 'Message', exact: true });
        await expect(poster).toHaveAttribute('width', '96');
        await expect(poster).toHaveAttribute('height', '96');
        await page.evaluate(() => document.fonts.ready);
        await expect(stage.locator('.conversation-empty__message')).toBeInViewport({ ratio: 1 });
        await expect(composer).toBeInViewport({ ratio: 1 });
        expect(await composer.evaluate((field) => field.scrollHeight - field.clientHeight)).toBe(0);
        if (width === 720) {
          await expect(panel).toBeInViewport({ ratio: 1 });
          await expect(poster).toBeInViewport({ ratio: 1 });
        } else {
          await expect(composer).toBeFocused();
          await poster.scrollIntoViewIfNeeded();
          await expect(poster).toBeInViewport({ ratio: 1 });
          await expect(composer).toBeInViewport({ ratio: 1 });
          await page.keyboard.press('Tab');
          const attach = page.getByRole('button', { name: 'Attach files', exact: true });
          await expect(attach).toBeFocused();
          await expect(attach).toBeInViewport({ ratio: 1 });
        }
        expect(fixture.writes).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });
  }

  for (const textSize of ['medium', 'large']) {
    test(`LOCAL active conversation composer ${theme} ${textSize} fits at 195x422`, async ({
      page,
      baseURL,
    }) => {
      if (!baseURL) throw new Error('The active composer fixture requires a preview URL');
      await page.setViewportSize({ width: 195, height: 422 });
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.addInitScript(
        ({ theme, textSize }) => {
          localStorage.setItem('cma:appearance', theme);
          localStorage.setItem('cma:system-text-size', textSize);
        },
        { theme, textSize },
      );
      const fixture = new LocalAgentV2();
      try {
        await fixture.route(page, baseURL);
        addActiveConversation(fixture);
        await page.goto('/agents/agt_contract');
        await expect(page.getByText('Running a tool', { exact: true })).toBeVisible();
        const editor = page.getByRole('textbox', { name: 'Message', exact: true });
        const field = page.locator('.agent-composer__box');
        await expect(editor).toHaveAttribute(
          'placeholder',
          "Add a follow-up — it'll be queued while the agent works",
        );
        await page.evaluate(() => document.fonts.ready);
        await expect(editor).toBeInViewport({ ratio: 1 });
        await expect(field).toBeInViewport({ ratio: 1 });
        const fitsPlaceholder = await editor.evaluate((element) => {
          if (!(element instanceof HTMLTextAreaElement)) return false;
          // Measure with the native text wrapping and restore the empty editor before paint.
          const previous = element.value;
          try {
            element.value = element.placeholder;
            return element.scrollHeight <= element.clientHeight;
          } finally {
            element.value = previous;
          }
        });
        expect(fitsPlaceholder).toBe(true);
        await tabTo(editor);
        await expect(editor).toBeFocused();
        const hasRoomForOutline = await field.evaluate((element) => {
          const bounds = element.getBoundingClientRect();
          const clip = element.closest('.agent-surface__input')?.getBoundingClientRect();
          const outline = Number.parseFloat(getComputedStyle(element).outlineWidth);
          return clip !== undefined && bounds.top - outline >= clip.top;
        });
        expect(hasRoomForOutline).toBe(true);
        await page.keyboard.press('Tab');
        const attach = page.getByRole('button', { name: 'Attach files', exact: true });
        await expect(attach).toBeFocused();
        await expect(attach).toBeInViewport({ ratio: 1 });
        expect(fixture.writes).toEqual([]);
      } finally {
        await fixture.close(page);
      }
    });

    test(`LOCAL active conversation activity ${theme} ${textSize} fits at 195x422`, async ({
      page,
      baseURL,
      browserName,
    }) => {
      if (!baseURL) throw new Error('The active conversation fixture requires a preview URL');
      await page.setViewportSize({ width: 195, height: 422 });
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.addInitScript(
        ({ theme, textSize }) => {
          localStorage.setItem('cma:appearance', theme);
          localStorage.setItem('cma:system-text-size', textSize);
        },
        { theme, textSize },
      );
      const fixture = new LocalAgentV2();
      let releaseLoading!: () => void;
      const loadingResponses = new Promise<void>((resolve) => {
        releaseLoading = resolve;
      });
      try {
        await fixture.route(page, baseURL);
        await page.route(
          /\/api\/agent-manager\/v1\/agents\/agt_contract\/settings$|\/auth\/connections\/check$/,
          async (route) => {
            await loadingResponses;
            await route.fallback();
          },
        );
        // The touch target exercises the tighter loading layout at Larger text.
        const cdp =
          browserName === 'chromium' ? await page.context().newCDPSession(page) : undefined;
        await cdp?.send('Emulation.setTouchEmulationEnabled', { enabled: true });
        addActiveConversation(fixture);
        await page.goto('/agents/agt_contract');
        const phase = page.getByText('Running a tool', { exact: true });
        const timer = page.locator('[data-tone=active] time');
        const activity = page.getByRole('button', { name: 'View activity', exact: true });
        const hint = page.getByText(
          'Stop is unavailable because this turn has no bound response.',
          {
            exact: true,
          },
        );
        await expect(phase).toBeVisible();
        await page.evaluate(() => document.fonts.ready);
        const loading = page.getByText('Loading Agent settings…', { exact: true });
        await expect(loading).toBeVisible();
        await tabTo(activity);
        await expectActivityFocusRing(activity);
        await cdp?.send('Emulation.setTouchEmulationEnabled', { enabled: false });
        releaseLoading();
        await expect(loading).toBeHidden();
        await expect(phase).toHaveText('Running a tool');
        await expect(phase.locator('..')).toBeInViewport({ ratio: 1 });
        await expect(phase.locator('..')).toHaveCSS('text-overflow', 'ellipsis');
        await expect(timer).toBeHidden();
        await expect(activity).toBeInViewport({ ratio: 1 });
        await expect(hint).toBeInViewport({ ratio: 1 });
        await expect(
          page.getByRole('button', { name: /^Stop response/ }),
        ).toHaveAccessibleDescription(
          'Stop is unavailable because this turn has no bound response.',
        );
        await tabTo(activity);
        await expectActivityFocusRing(activity);
        await page.keyboard.press('Enter');
        const panel = page.getByRole('dialog', { name: 'Activity' });
        await expect(panel).toBeVisible();
        await expect(panel.getByText('Elapsed', { exact: true })).toBeVisible();
        await expect(panel.getByText(/\d+[ms]/)).toBeVisible();
        await page.keyboard.press('Escape');
        await expect(activity).toHaveAttribute('aria-expanded', 'false');
        await expect(activity).toBeInViewport({ ratio: 1 });
        expect(fixture.writes).toEqual([]);
      } finally {
        releaseLoading();
        await fixture.close(page);
      }
    });
  }
}
