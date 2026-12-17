import { expect, test } from '@playwright/test';
import { readFileSync } from 'node:fs';
import { channelCapabilities, cmaSession, gatewaySession } from '../build/fixtures/eventGateway';
import { publisherFixture } from './public-journeys.fixture';
import { expectFieldError, expectFieldErrorCleared } from './field-error';

for (const width of [390, 1600]) {
  for (const appearance of ['light', 'dark'] as const) {
    test(`LOCAL Trigger draft badge artwork at ${width}px in ${appearance}`, async ({
      page,
      baseURL,
    }, info) => {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: appearance, reducedMotion: 'reduce' });
      await page.addInitScript(
        (theme) => localStorage.setItem('cma:appearance', theme),
        appearance,
      );
      const { harness, boundary } = await publisherFixture(page, baseURL!, 'owner');
      await page.goto('/triggers/manage');
      const next = page.getByRole('button', { name: 'Next', exact: true });
      await next.click();
      await next.click();
      const labels = page.getByRole('group', { name: 'Button label (draft previews)' });
      const keys = ['open_in_cma', 'chat_with_this', 'run_with_cma', 'try_it'];
      const sharedMark = readFileSync(
        new URL(`../src/assets/brand/pixel/mark-${appearance}.svg`, import.meta.url),
        'utf8',
      );
      for (const [index, key] of keys.entries()) {
        // These fixtures record the output of the public badge route.
        const publicBadge = readFileSync(
          new URL(
            `../../api/crates/layer1-public/tests/fixtures/trigger-badges/${key}-${appearance}-available.svg`,
            import.meta.url,
          ),
          'utf8',
        );
        const row = labels.locator('label').nth(index);
        const artwork = row.locator('svg');
        const radio = row.getByRole('radio');
        await expect(radio).toHaveAccessibleName(
          publicBadge.match(/<title[^>]*>([^<]+)<\/title>/)![1]!,
        );
        await expect(row.getByText('Draft', { exact: true })).toBeVisible();
        await expect(artwork).toHaveAttribute(
          'viewBox',
          publicBadge.match(/viewBox="([^"]+)"/)![1]!,
        );
        await expect(artwork.locator('rect')).toHaveCSS(
          'fill',
          appearance === 'dark' ? 'rgb(13, 17, 23)' : 'rgb(255, 255, 255)',
        );
        const mark = await artwork.locator('image').getAttribute('href');
        const response = await page.request.get(new URL(mark!, baseURL).href);
        expect(response.ok()).toBe(true);
        const svg = await response.text();
        expect(svg.trim()).toBe(sharedMark.trim());
      }
      await labels.screenshot({ path: info.outputPath(`draft-badges-${width}-${appearance}.png`) });
      const theme = page.getByRole('button', { name: 'Theme', exact: true });
      await theme.click();
      await page
        .getByRole('option', { name: appearance === 'dark' ? 'Light' : 'Dark', exact: true })
        .click();
      await expect(labels.locator('.trigger-draft-badge').first()).toHaveAttribute(
        'data-theme',
        appearance === 'dark' ? 'light' : 'dark',
      );
      expect(harness.commands).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
    });
  }
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL Trigger publisher fields and review at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      const { harness, boundary } = await publisherFixture(page, baseURL!, 'owner');
      const drafts: unknown[] = [];
      page.on('request', (request) => {
        if (request.method() === 'POST' && new URL(request.url()).pathname === '/api/v1/triggers')
          drafts.push(request.postDataJSON());
      });
      await page.goto('/triggers/manage');
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      const steps = page.getByRole('list', { name: 'Publishing steps' });
      await expect(steps.getByRole('listitem')).toHaveCount(5);
      await expect(steps.locator('[aria-current="step"]')).toContainText('What it opens');
      await expect(steps).toHaveCSS('column-gap', '8px');
      await expect(steps.getByRole('listitem').first()).toHaveCSS('font-size', '13px');
      const model = page.getByRole('textbox', { name: 'Model', exact: true });
      const modelError = 'Enter a model or leave it at the deployment default.';
      const next = page.getByRole('button', { name: 'Next', exact: true });
      const back = page.getByRole('button', { name: 'Back', exact: true });
      await expect(model).toHaveAccessibleDescription('Leave blank to use the deployment default.');
      await model.fill('  ');
      await next.press('Enter');
      await expect(model).toBeFocused();
      await expectFieldError(model, modelError);
      await expect(page.getByRole('alert').filter({ hasText: modelError })).toBeVisible();
      expect(drafts).toHaveLength(0);
      await model.clear();
      await expect(model).toHaveAccessibleDescription('Leave blank to use the deployment default.');
      await expectFieldErrorCleared(model);
      await page
        .getByLabel('GitHub repository (optional)')
        .fill('https://github.com/example/repository');
      await page.getByLabel('GitHub repository ref').fill('b'.repeat(40));

      const reasoning = page.getByRole('button', { name: 'Reasoning effort', exact: true });
      const permissions = page.getByRole('button', { name: 'Permission level', exact: true });
      await expect(permissions).toHaveText('Guarded');
      await reasoning.focus();
      await page.keyboard.press('Tab');
      await expect(permissions).toBeFocused();
      await page.keyboard.press('Shift+Tab');
      await page.keyboard.down('Enter');
      await expect(reasoning).toBeFocused();
      await expect(reasoning).toHaveAttribute('aria-expanded', 'false');
      await page.keyboard.up('Enter');
      const choices = page.getByRole('listbox', { name: 'Reasoning effort' }).getByRole('option');
      await expect(choices).toHaveText(['Minimal', 'Low', 'Medium', 'High', 'Very high']);
      await page.keyboard.press('End');
      await expect(choices.last()).toBeFocused();
      await page.keyboard.press('Enter');
      await page.keyboard.press('Tab');
      await expect(permissions).toBeFocused();
      await expect(reasoning).toHaveText('Very high');

      await next.press('Enter');
      await expect(page.getByRole('heading', { name: 'When someone clicks again' })).toBeFocused();
      await next.press('Enter');
      await page.getByRole('textbox', { name: 'title', exact: true }).fill('Project notes');
      const add = page.getByRole('button', { name: 'Add quick message' });
      const fields = ['Name', 'Description', 'Message text'] as const;
      const row = (index: number) =>
        page.getByRole('group', { name: `Quick message ${index}`, exact: true });
      for (const [index, message] of ['First', 'Second', 'Third'].entries()) {
        await add.press('Enter');
        for (const field of fields) {
          await row(index + 1)
            .getByLabel(field, { exact: true })
            .fill(`${message} ${field}`);
        }
      }
      const remove = (index: number) =>
        page
          .getByRole('button', { name: `Remove quick message ${index}`, exact: true })
          .press('Enter');
      await remove(2);
      await expect(row(2).getByLabel('Name', { exact: true })).toBeFocused();
      for (const field of fields) {
        await expect(row(1).getByLabel(field, { exact: true })).toHaveValue(`First ${field}`);
        await expect(row(2).getByLabel(field, { exact: true })).toHaveValue(`Third ${field}`);
      }
      await remove(2);
      await expect(row(1).getByLabel('Name', { exact: true })).toBeFocused();
      await remove(1);
      await expect(add).toBeFocused();
      await next.press('Enter');
      await next.press('Enter');
      const reviewValue = (label: string) =>
        page
          .locator('dl div')
          .filter({ has: page.locator('dt').getByText(label, { exact: true }) })
          .locator('dd');
      await expect(reviewValue('Reasoning effort')).toHaveText('Very high');
      await expect(reviewValue('Permission level')).toHaveText('Guarded');

      for (let index = 0; index < 4; index += 1) await back.press('Enter');
      await expect(reasoning).toHaveText('Very high');
      await expect(permissions).toHaveText('Guarded');
      await permissions.focus();
      await page.keyboard.down('Enter');
      await expect(permissions).toBeFocused();
      await expect(permissions).toHaveAttribute('aria-expanded', 'false');
      await page.keyboard.up('Enter');
      await page.getByRole('option', { name: 'Autonomous', exact: true }).press('Enter');
      await expect(permissions).toBeFocused();
      await expect(permissions).toHaveText('Autonomous');
      for (let index = 0; index < 4; index += 1) await next.press('Enter');
      await expect(page.getByRole('heading', { name: 'Publish', exact: true })).toBeFocused();
      await expect(reviewValue('Permission level')).toHaveText('Autonomous');
      await expect(reviewValue('Reasoning effort')).toHaveText('Very high');
      await expect(reviewValue('Model')).toHaveText('Deployment default');

      const publish = page.getByRole('button', { name: 'Publish revision 1', exact: true });
      await expect(publish).toBeDisabled();
      await page
        .getByRole('checkbox', { name: 'Publish revision 1 of Project notes' })
        .press('Space');
      let releaseDraft!: () => void;
      const draftGate = new Promise<void>((resolve) => {
        releaseDraft = resolve;
      });
      await page.route('**/api/v1/triggers', async (route) => {
        if (route.request().method() === 'POST') await draftGate;
        await route.fallback();
      });
      try {
        await publish.press('Enter');
        await expect(publish).toBeDisabled();
        await expect(page.getByRole('heading', { name: 'Publish', exact: true })).toBeFocused();
      } finally {
        releaseDraft();
      }
      await expect(
        page.getByRole('heading', { name: 'Embed revision 1', exact: true }),
      ).toBeFocused();
      expect(drafts).toHaveLength(1);
      expect(drafts[0]).toMatchObject({
        content: {
          target: {
            inline: { agent: { reasoning_effort: 'x_high', permission_mode: 'autonomous' } },
          },
        },
      });
      expect(drafts[0]).not.toHaveProperty('content.target.inline.agent.model');
      expect(harness.commands.filter((command) => command.path.endsWith('/publish'))).toHaveLength(
        1,
      );
      expect(boundary.errors).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
    });
  }
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL keeps unresolved quick message errors at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      const { harness, boundary } = await publisherFixture(page, baseURL!, 'owner');
      await page.goto('/triggers/manage');
      const next = page.getByRole('button', { name: 'Next', exact: true });
      await expect(page.getByRole('heading', { name: 'What it opens' })).toBeVisible();
      await next.press('Enter');
      await expect(page.getByRole('heading', { name: 'When someone clicks again' })).toBeFocused();
      await next.press('Enter');
      await expect(page.getByRole('heading', { name: 'What it says' })).toBeFocused();
      await next.press('Enter');
      await expectFieldError(
        page.getByRole('textbox', { name: 'title', exact: true }),
        'Enter a title of 1 to 120 bytes.',
      );
      const dividers = await page
        .getByRole('list', { name: 'Publishing steps' })
        .locator('.trigger-steps__number')
        .evaluateAll((numbers) => numbers.map((number) => number.getBoundingClientRect().bottom));
      expect(dividers).toHaveLength(5);
      expect(Math.max(...dividers) - Math.min(...dividers)).toBeLessThan(1);
      await page.getByRole('textbox', { name: 'title', exact: true }).fill('Project notes');
      await page.getByRole('button', { name: 'Add quick message' }).click();
      const message = page.getByRole('group', { name: 'Quick message 1' });
      const name = message.getByLabel('Name', { exact: true });
      const description = message.getByLabel('Description', { exact: true });
      const text = message.getByLabel('Message text', { exact: true });
      await next.press('Enter');
      await expect(name).toBeFocused();
      for (const field of [name, description, text])
        await expect(field).toHaveAttribute('aria-invalid', 'true');
      await name.fill('First');
      await expectFieldErrorCleared(name);
      await expect(description).toHaveAttribute('aria-invalid', 'true');
      await expect(text).toHaveAttribute('aria-invalid', 'true');
      await description.fill('Description');
      await expectFieldErrorCleared(description);
      await expect(text).toHaveAttribute('aria-invalid', 'true');
      await text.fill('Message');
      await expectFieldErrorCleared(text);
      await next.press('Enter');
      await expect(page.getByRole('heading', { name: 'Where it lives' })).toBeFocused();
      expect(harness.commands).toHaveLength(0);
      expect(boundary.errors).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
    });
  }
}

for (const theme of ['light', 'dark'] as const) {
  test(`LOCAL Your Triggers mobile selector retains its typography in ${theme}`, async ({
    page,
    baseURL,
  }, info) => {
    await page.setViewportSize({ width: 390, height: 900 });
    await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
    await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
    await publisherFixture(page, baseURL!, 'owner');
    await page.goto('/triggers/manage');

    const rail = page.getByRole('navigation', { name: 'Your Triggers' });
    const selector = rail.getByRole('button', { name: 'Your Triggers' });
    await expect(selector).toBeVisible();
    await expect(selector).toHaveText('New Trigger');
    await selector.screenshot({ path: info.outputPath('mobile-trigger-selector.png') });
    await expect(selector).toHaveCSS('font-weight', '500');
    await expect(selector).toHaveCSS('font-size', '14px');
    await expect(selector).toHaveCSS('line-height', '22px');
  });
}

for (const width of [1440, 390]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL Trigger leave warning pauses across services at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      const { boundary, harness } = await publisherFixture(page, baseURL!, 'owner');
      await page.route(`${baseURL}/auth/session`, (route) =>
        route.fulfill({
          json: { ...cmaSession, capabilities: [...cmaSession.capabilities, 'publish_triggers'] },
        }),
      );
      await page.route(
        (url) => url.origin === baseURL && url.pathname === '/api/v1/bots',
        (route) =>
          route.request().method() === 'GET'
            ? route.fulfill({ json: { items: [], next_after: null } })
            : route.fallback(),
      );
      await page.route(`${baseURL}/api/event-gateway/**`, (route) => {
        if (route.request().method() !== 'GET') return route.fallback();
        const path = new URL(route.request().url()).pathname;
        if (path.endsWith('/auth/session')) return route.fulfill({ json: gatewaySession });
        if (path.endsWith('/v1/channel-capabilities'))
          return route.fulfill({ json: channelCapabilities });
        if (path.endsWith('/v1/channels') || path.endsWith('/v1/connections'))
          return route.fulfill({ json: { items: [], next_cursor: null } });
        return route.fallback();
      });

      const button = (name: string) => page.getByRole('button', { name, exact: true });
      const drawer = page.getByRole('dialog', { name: 'Navigation', exact: true });
      const openNavigation = async () => {
        if (width === 390 && !(await drawer.isVisible())) await button('Show navigation').click();
      };
      const follow = async (name: string) => {
        await openNavigation();
        await page.getByRole('link', { name, exact: true }).click();
      };
      const reloadWarns = () =>
        page.evaluate(() => !window.dispatchEvent(new Event('beforeunload', { cancelable: true })));
      const dialog = page.getByRole('dialog', { name: 'Leave without saving?', exact: true });
      const systemPrompt = page.getByRole('textbox', { name: 'System prompt', exact: true });

      await page.goto('/triggers/manage');
      await systemPrompt.fill('Synthetic draft');
      await expect.poll(reloadWarns).toBe(true);
      await follow('Event Gateway');
      await expect(dialog).toBeVisible();
      await button('Stay').click();
      await expect(dialog).toBeHidden();
      await expect(page).toHaveURL(/\/triggers\/manage$/);
      await expect(systemPrompt).toHaveValue('Synthetic draft');

      await follow('Event Gateway');
      await button('Leave without saving').click();
      await expect(page.getByRole('heading', { name: 'Connect events to action' })).toBeVisible();
      await openNavigation();
      await button('Consumers').click();
      await expect(page).toHaveURL(/\/bots$/);
      await expect(page.getByRole('heading', { name: 'An agent for every event' })).toBeVisible();
      await expect(dialog).toBeHidden();
      await expect.poll(reloadWarns).toBe(false);
      await openNavigation();
      await button('Channels').click();
      await expect(page).toHaveURL(/\/event-gateway$/);
      await follow('Agent Manager');
      await expect(page).toHaveURL(/\/triggers\/manage$/);
      await expect(systemPrompt).toBeVisible();
      await expect(systemPrompt).toHaveValue('Synthetic draft');
      await expect.poll(reloadWarns).toBe(true);

      await follow('Event Gateway');
      await expect(dialog).toBeVisible();
      await page.keyboard.press('Escape');
      await expect(dialog).toBeHidden();
      await expect(page).toHaveURL(/\/triggers\/manage$/);
      await expect(systemPrompt).toHaveValue('Synthetic draft');
      await systemPrompt.fill('Edited after returning');
      await page.evaluate(() => window.history.back());
      await expect(dialog).toBeVisible();
      await expect(page).toHaveURL(/\/triggers\/manage$/);
      await button('Stay').click();
      await expect(dialog).toBeHidden();
      await expect(systemPrompt).toHaveValue('Edited after returning');

      const closeWarning = page.waitForEvent('dialog');
      await page.close({ runBeforeUnload: true });
      const warning = await closeWarning;
      expect(warning.type()).toBe('beforeunload');
      await warning.dismiss();
      await expect(systemPrompt).toHaveValue('Edited after returning');

      await page.evaluate(() => window.history.back());
      await expect(dialog).toBeVisible();
      await button('Leave without saving').click();
      await expect(page).toHaveURL(/\/event-gateway$/);
      await expect(page.getByRole('heading', { name: 'Connect events to action' })).toBeVisible();
      await expect.poll(reloadWarns).toBe(false);
      const closed = page.waitForEvent('close');
      await page.close({ runBeforeUnload: true });
      await closed;

      expect(harness.commands).toEqual([]);
      expect(boundary.writes).toEqual([]);
      expect(boundary.errors).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
    });
  }
}
