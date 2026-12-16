import { expect, test } from '@playwright/test';
import type { Locator } from '@playwright/test';
import { publisherFixture } from './public-journeys.fixture';
import { expectFieldError, expectFieldErrorCleared } from './field-error';
import { emulateHidden } from './fe-auth-reads.fixture';

const longSourceUrl = 'https://example.org/release?name=' + 'x'.repeat(460) + '#intro';

async function expectReadableSource(review: Locator, label: string, url: string) {
  const row = review.getByRole('listitem').filter({ hasText: url });
  const labelText = row.getByText(label, { exact: true });
  const urlText = row.getByText(url, { exact: true });
  await expect(labelText).toBeVisible();
  await expect(urlText).toBeVisible();
  await expect
    .poll(() =>
      labelText.evaluate((node) => {
        const range = document.createRange();
        range.selectNodeContents(node);
        return range.getClientRects().length;
      }),
    )
    .toBe(1);
  expect(
    await urlText.evaluate((node) => {
      const range = document.createRange();
      range.selectNodeContents(node);
      const row = node.closest('li')!.getBoundingClientRect();
      return [...range.getClientRects()].every(
        (rect) => rect.left >= row.left - 1 && rect.right <= row.right + 1,
      );
    }),
  ).toBe(true);
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL Trigger Picker typeahead waits for confirmation at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      await publisherFixture(page, baseURL!, 'owner');
      await page.goto('/triggers/manage');
      for (const [label, initial, key, match] of [
        ['Reasoning effort', 'Medium', 'h', 'High'],
        ['Permission level', 'Guarded', 'a', 'Autonomous'],
      ] as const) {
        const picker = page.getByRole('button', { name: label, exact: true });
        const choices = page.getByRole('listbox', { name: label, exact: true });
        await expect(picker).toHaveText(initial);
        await picker.focus();
        await page.keyboard.press('Enter');
        await page.keyboard.press(key);
        await expect(choices.getByRole('option', { name: match, exact: true })).toBeFocused();
        await expect(choices.getByRole('option', { name: initial, exact: true })).toHaveAttribute(
          'aria-selected',
          'true',
        );
        await page.keyboard.press('Escape');
        await expect(choices).toBeHidden();
        await expect(picker).toBeFocused();
        await expect(picker).toHaveText(initial);
        await page.keyboard.press('Enter');
        await page.keyboard.press(key);
        await expect(choices.getByRole('option', { name: match, exact: true })).toBeFocused();
        await page.keyboard.press('Enter');
        await expect(picker).toBeFocused();
        await expect(picker).toHaveText(match);
      }
    });
  }
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL keeps the pending Trigger source through Review and Back at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      const { harness, boundary } = await publisherFixture(page, baseURL!, 'owner');
      const placementRequests: unknown[] = [];
      page.on('request', (request) => {
        if (
          request.method() === 'POST' &&
          /^\/api\/v1\/triggers\/[^/]+\/placements$/.test(new URL(request.url()).pathname)
        ) {
          placementRequests.push(request.postDataJSON());
        }
      });

      await page.goto('/triggers/manage');
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      const repository = harness.fixture.publicJourneys.repository;
      await page.getByLabel('GitHub repository (optional)').fill(repository.url);
      await page.getByLabel('GitHub repository ref').fill(repository.reference);
      const next = page.getByRole('button', { name: 'Next', exact: true });
      await next.press('Enter');
      await next.press('Enter');
      await page.getByRole('textbox', { name: 'title', exact: true }).fill('Source review');
      await next.press('Enter');
      const label = page.getByRole('textbox', { name: 'Source label', exact: true });
      const url = page.getByRole('textbox', { name: 'Source URL', exact: true });
      const sourcesHeading = page.getByRole('heading', { name: 'Where it lives', exact: true });
      await expect(sourcesHeading).toBeFocused();
      await label.fill('é'.repeat(41));
      await url.fill('http://example.org/release');
      await next.press('Enter');
      await expect(label).toBeFocused();
      await expectFieldError(label, 'Keep the placement label within 80 bytes.');
      await label.fill('Release  notes');
      await expectFieldErrorCleared(label);
      await next.press('Enter');
      const error = 'Enter an HTTPS source URL within 512 bytes and without credentials.';
      await expect(page.getByRole('alert').filter({ hasText: error })).toBeVisible();
      await expectFieldError(url, error);
      await expect(url).toBeFocused();
      await expect(label).toHaveValue('Release  notes');

      const source = {
        label: 'Release  notes',
        source_url: longSourceUrl,
      };
      expect(new TextEncoder().encode(source.source_url)).toHaveLength(499);
      await url.fill(source.source_url);
      await expectFieldErrorCleared(url);
      await next.press('Enter');
      const publishHeading = page.getByRole('heading', { name: 'Publish', exact: true });
      const review = page.getByRole('region', { name: 'Source URLs', exact: true });
      await expect(publishHeading).toBeFocused();
      await expectReadableSource(review, 'Release notes', source.source_url);

      await page.getByRole('button', { name: 'Back', exact: true }).press('Enter');
      await expect(sourcesHeading).toBeFocused();
      await expect(label).toHaveValue(source.label);
      await expect(url).toHaveValue(source.source_url);
      await next.press('Enter');
      await expect(review.getByText(source.source_url, { exact: true })).toBeVisible();
      expect(placementRequests).toEqual([]);
      expect(harness.commands).toEqual([]);

      await page
        .getByRole('checkbox', { name: 'Publish revision 1 of Source review' })
        .press('Space');
      const publish = page.getByRole('button', { name: 'Publish revision 1', exact: true });
      let releaseSource!: () => void;
      const sourceGate = new Promise<void>((resolve) => {
        releaseSource = resolve;
      });
      await page.route('**/api/v1/triggers/*/placements', async (route) => {
        if (route.request().method() === 'POST') await sourceGate;
        await route.fallback();
      });
      try {
        await publish.press('Enter');
        await expect(publish).toBeDisabled();
        await expect(publishHeading).toBeFocused();
      } finally {
        releaseSource();
      }
      await expect(page.getByRole('heading', { name: 'Embed revision 1' })).toBeFocused();
      expect(placementRequests).toEqual([source]);
      expect(
        harness.commands
          .filter(
            (command) => command.path.endsWith('/placements') || command.path.endsWith('/publish'),
          )
          .map((command) => command.path.split('/').at(-1)),
      ).toEqual(['placements', 'publish']);
      expect(boundary.errors).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
    });

    test(`LOCAL reviews a saved long Trigger source at ${width}px in ${theme}`, async ({
      page,
      baseURL,
    }) => {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
      const { harness, boundary } = await publisherFixture(page, baseURL!, 'owner');
      await page.goto('/triggers/manage');
      await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
      const repository = harness.fixture.publicJourneys.repository;
      await page.getByLabel('GitHub repository (optional)').fill(repository.url);
      await page.getByLabel('GitHub repository ref').fill(repository.reference);
      const next = page.getByRole('button', { name: 'Next', exact: true });
      await next.press('Enter');
      await next.press('Enter');
      await page.getByRole('textbox', { name: 'title', exact: true }).fill('Source review');
      await next.press('Enter');
      await page.getByRole('textbox', { name: 'Source label', exact: true }).fill('Release notes');
      await page.getByRole('textbox', { name: 'Source URL', exact: true }).fill(longSourceUrl);
      await page.getByRole('button', { name: 'Add source URL', exact: true }).click();
      await expect(page.getByRole('button', { name: 'Remove Release notes' })).toBeVisible();
      const label = page.getByRole('textbox', { name: 'Source label', exact: true });
      const url = page.getByRole('textbox', { name: 'Source URL', exact: true });
      await label.fill('Discard this draft');
      await url.fill('https://example.org/discard');
      await page.getByRole('button', { name: 'Discard pending source' }).press('Enter');
      await expect(label).toBeFocused();
      await expect(label).toHaveValue('');
      await expect(url).toHaveValue('');
      await next.press('Enter');
      await expectReadableSource(
        page.getByRole('region', { name: 'Source URLs', exact: true }),
        'Release notes',
        longSourceUrl,
      );
      await expect(page.getByText('Discard this draft', { exact: true })).toHaveCount(0);
      expect(
        harness.commands.filter((command) => command.path.endsWith('/placements')),
      ).toHaveLength(1);
      expect(harness.commands.some((command) => command.path.endsWith('/publish'))).toBe(false);
      expect(boundary.errors).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
    });
  }
}

for (const width of [390, 1600]) {
  for (const theme of ['light', 'dark'] as const) {
    test(`LOCAL first draft save preserves the originating step at ${width}px in ${theme}`, async ({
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
      const repository = harness.fixture.publicJourneys.repository;
      await page.getByLabel('GitHub repository (optional)').fill(repository.url);
      await page.getByLabel('GitHub repository ref').fill(repository.reference);
      await next.press('Enter');
      await next.press('Enter');
      await page.getByRole('textbox', { name: 'title', exact: true }).fill('Saved draft');
      await next.press('Enter');
      const heading = page.getByRole('heading', { name: 'Where it lives', exact: true });
      await expect(heading).toBeFocused();
      await page.getByRole('button', { name: 'Save draft', exact: true }).press('Enter');
      await expect(page).toHaveURL(/\/triggers\/manage\/.+/);
      await expect(heading).toBeFocused();
      expect(
        harness.commands.filter((command) => command.path === '/api/v1/triggers'),
      ).toHaveLength(1);
      expect(boundary.errors).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
    });
  }
}

for (const theme of ['light', 'dark'] as const) {
  test(`LOCAL mobile Trigger navigation keeps keyboard focus across a session recheck in ${theme}`, async ({
    page,
    baseURL,
  }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
    await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
    const { harness } = await publisherFixture(page, baseURL!, 'owner');
    await page.goto('/triggers/manage');
    const heading = page.getByRole('heading', { name: 'What it opens', exact: true });
    const picker = page.getByRole('button', { name: 'Your Triggers', exact: true });
    await expect(heading).toBeFocused();
    await expect(picker).toBeEnabled();
    await page.getByRole('button', { name: 'New Trigger', exact: true }).focus();
    await page.keyboard.press('Tab');
    await expect(picker).toBeFocused();

    let release!: () => void;
    const waiting = new Promise<void>((resolve) => {
      release = resolve;
    });
    const started = page.waitForRequest(
      (request) => new URL(request.url()).pathname === '/auth/session',
    );
    await page.route('**/auth/session', async (route) => {
      await waiting;
      await route.fallback();
    });
    const refreshed = page.waitForResponse(
      (response) => new URL(response.url()).pathname === '/auth/session',
    );
    try {
      await emulateHidden(page, true);
      await emulateHidden(page, false);
      await started;
      await expect(heading).toBeVisible();
      await expect(picker).toBeFocused();
    } finally {
      release();
    }
    await refreshed;
    await expect(picker).toBeFocused();
    await page.keyboard.press('Enter');
    const choices = page.getByRole('listbox', { name: 'Your Triggers', exact: true });
    await expect(choices.getByRole('option', { name: 'New Trigger', exact: true })).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(choices).toBeHidden();
    await expect(picker).toBeFocused();
    expect(harness.commands).toEqual([]);
  });
}
