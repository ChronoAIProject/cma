import { createHash } from 'node:crypto';
import { expect, test } from '@playwright/test';
import { openDelivery, setupHtmlPreview } from './html-preview-fixtures';

const name = 'weekly-operations-report-service-availability-and-response-times.html';
const clean = `<h1>Weekly operations report</h1>
<svg role="img" width="120" height="60" viewBox="0 0 120 60">
  <title>Daily response time</title>
  <rect x="4" y="8" width="24" height="52" fill="#167e61"/>
  <rect x="40" y="18" width="24" height="42" fill="#167e61"/>
</svg>`;
const filtered = `${clean}<a href="https://example.test/report">Full report</a>
<script>/* Interactive report controls */</script>`;
const warning = 'Some scripts or external links were removed from this static preview.';

for (const width of [390, 1440]) {
  for (const colorScheme of ['light', 'dark'] as const) {
    test.describe(`${colorScheme} ${width}px`, () => {
      test.use({ colorScheme, viewport: { width, height: 844 } });

      test('keeps deliverable chrome in two rows and warns only for blocked active content', async ({
        page,
        baseURL,
      }) => {
        await setupHtmlPreview(page, baseURL!, [
          [name, Buffer.from(clean)],
          ['filtered.html', Buffer.from(filtered)],
        ]);
        await page.goto('/agents/agt_contract');
        const card = await openDelivery(page, name);
        const panel = page.getByRole('complementary', { name: 'Deliverable preview' });
        const frame = panel.frameLocator('iframe');
        await expect(
          frame.getByRole('heading', { name: 'Weekly operations report' }),
        ).toBeVisible();
        await expect(frame.locator('svg rect')).toHaveCount(2);
        await expect(panel.getByText(warning)).toHaveCount(0);
        await expect(panel.getByRole('button', { name: 'Retry preview' })).toHaveCount(0);
        await expect(panel.getByText('Verify on download')).toHaveCount(0);

        const filename = panel.getByRole('heading', { name });
        await expect(filename).toHaveAttribute('title', name);
        await expect(filename).toHaveCSS('text-overflow', 'ellipsis');
        const close = panel.getByRole('button', { name: 'Close preview' });
        const [heading, badge, closeIcon, tabs, expand, download, canvas] = await Promise.all(
          [
            filename,
            panel.getByText('Live file', { exact: true }),
            close,
            panel.getByRole('tablist', { name: 'HTML view' }),
            panel.getByRole('button', { name: 'Expand preview' }),
            panel.getByRole('button', { name: `Download ${name}` }),
            panel.locator('iframe'),
          ].map((item) => item.boundingBox()),
        );
        expect(heading!.y + heading!.height / 2).toBeCloseTo(badge!.y + badge!.height / 2, 0);
        expect(badge!.x + badge!.width).toBeLessThan(closeIcon!.x);
        expect(heading!.y).toBeLessThan(tabs!.y);
        expect(tabs!.x + tabs!.width).toBeLessThan(expand!.x);
        expect(expand!.y).toBe(download!.y);
        expect(download!.y + download!.height).toBeLessThan(canvas!.y);
        await expect(panel.locator('footer')).toHaveCSS('white-space', 'nowrap');
        await close.click();
        await expect(card).toBeFocused();

        await openDelivery(page, 'filtered.html');
        await expect(frame.getByText('Full report')).toBeVisible();
        await expect(frame.locator('a[href], script')).toHaveCount(0);
        await expect(panel.getByRole('status').filter({ hasText: warning })).toBeVisible();
      });
    });
  }
}

test('the emitted shell authorizes its exact renderer bytes', async ({ request }) => {
  const response = await request.get('/html-preview-renderer.html');
  expect(response.ok()).toBe(true);
  expect(response.headers()['content-security-policy']).toBe(
    "sandbox allow-scripts; frame-ancestors 'self'; base-uri 'none'; form-action 'none'",
  );
  expect(response.headers()['referrer-policy']).toBe('no-referrer');
  expect(response.headers()['cache-control']).toBe('no-store');
  const html = await response.text();
  const script = /<script>([\s\S]*)<\/script>/.exec(html)?.[1];
  expect(script).toBeTruthy();
  expect(html).toContain(`'sha256-${createHash('sha256').update(script!).digest('base64')}'`);
  expect(html).not.toContain("'unsafe-inline'");
});
