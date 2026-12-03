import { readFileSync } from 'node:fs';
import { expect, test } from '@playwright/test';
import { LocalStartup, localTime } from './agent-startup-fixtures';

const posters = {
  light: readFileSync(
    new URL('../src/assets/brand/pixel/motions/ready/poster-light-32.png', import.meta.url),
  ),
  dark: readFileSync(
    new URL('../src/assets/brand/pixel/motions/ready/poster-dark-32.png', import.meta.url),
  ),
};

for (const width of [390, 1600]) {
  for (const scheme of ['light', 'dark'] as const) {
    test(`LOCAL assistant avatar follows appearance at ${width}px in ${scheme}`, async ({
      page,
      baseURL,
    }, info) => {
      const boundary = new LocalStartup();
      const answer = 'The assistant reply has an author.';
      boundary.events = [
        { seq: 1, appended_at: localTime, kind: { type: 'turn_started', turn_sequence: 1 } },
        { seq: 2, appended_at: localTime, kind: { type: 'agent_message', content: answer } },
        { seq: 3, appended_at: localTime, kind: { type: 'turn_completed', turn_sequence: 1 } },
      ];
      await boundary.route(page, baseURL!);
      await page.setViewportSize({ width, height: width === 390 ? 844 : 1000 });
      await page.emulateMedia({ colorScheme: scheme, reducedMotion: 'reduce' });
      await page.addInitScript(() => localStorage.setItem('cma:appearance', 'system'));
      await page.goto(`/agents/${boundary.agent.id}`);
      const message = page.getByRole('article', { name: 'Chrono Agent', exact: true }).filter({
        hasText: answer,
      });
      await message.scrollIntoViewIfNeeded();
      const avatar = message.locator('.message__avatar');
      const poster = avatar.locator('img');
      const copy = message.getByRole('button', { name: 'Copy content', exact: true });

      const checkPoster = async (theme: keyof typeof posters) => {
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
        await expect(avatar).toHaveAttribute('aria-hidden', 'true');
        await expect(poster).toHaveAttribute('alt', '');
        await expect(poster).toHaveCSS('width', '32px');
        await expect(poster).toHaveCSS('height', '32px');
        await expect(avatar.locator('svg, canvas')).toHaveCount(0);
        const source = await poster.evaluate(async (image: HTMLImageElement) => {
          await image.decode();
          return image.currentSrc;
        });
        const response = await page.request.get(source);
        expect(response.ok()).toBe(true);
        expect(await response.body()).toEqual(posters[theme]);
      };

      await checkPoster(scheme);
      await avatar.screenshot({ path: info.outputPath('assistant-avatar.png') });
      await copy.focus();
      await expect(copy).toBeFocused();
      await page.emulateMedia({ colorScheme: scheme === 'light' ? 'dark' : 'light' });
      await checkPoster(scheme === 'light' ? 'dark' : 'light');
      await expect(copy).toBeFocused();
      expect(boundary.errors).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.writes).toEqual([]);
    });
  }
}
