import { expect, test } from '@playwright/test';
import { publisherFixture } from './public-journeys.fixture';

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
      await label.fill('Release  notes');
      await url.fill('http://example.org/release');
      await next.press('Enter');
      const error = 'Enter an HTTPS source URL within 512 bytes and without credentials.';
      await expect(page.getByRole('alert').filter({ hasText: error })).toBeVisible();
      await expect(url).toHaveAccessibleDescription(error);
      await expect(url).toHaveAttribute('aria-invalid', 'true');
      await expect(url).toBeFocused();
      await expect(label).toHaveValue('Release  notes');

      const source = {
        label: 'Release  notes',
        source_url: 'https://example.org/release?name=with%20space&sort=desc#intro',
      };
      await url.fill(source.source_url);
      await next.press('Enter');
      const publishHeading = page.getByRole('heading', { name: 'Publish', exact: true });
      const review = page.getByRole('region', { name: 'Source URLs', exact: true });
      await expect(publishHeading).toBeFocused();
      await expect(review.getByText('Release notes', { exact: true })).toBeVisible();
      await expect(review.getByText(source.source_url, { exact: true })).toBeVisible();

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
  }
}
