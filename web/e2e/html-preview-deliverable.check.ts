import { createHash } from 'node:crypto';
import { createServer } from 'node:http';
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
const warning = 'Some content was removed from this static preview.';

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

      test('fills the preview stage during a failed file read and recovers on Retry', async ({
        page,
        baseURL,
      }) => {
        await setupHtmlPreview(page, baseURL!, [[name, Buffer.from(clean)]]);
        await page.route(
          '**/answers/**/download',
          (route) => route.fulfill({ status: 503, json: { message: 'Temporarily unavailable' } }),
          { times: 1 },
        );
        await page.goto('/agents/agt_contract');
        await openDelivery(page, name);
        const panel = page.getByRole('complementary', { name: 'Deliverable preview' });
        const stage = panel.getByRole('tabpanel', { name: 'Preview' });
        const retry = stage.getByRole('button', { name: 'Retry preview' });
        await expect(retry).toBeVisible();

        const [area, card, footer] = await Promise.all([
          stage.boundingBox(),
          stage.locator('.html-preview__message').boundingBox(),
          stage.locator('footer').boundingBox(),
        ]);
        expect(card!.y - area!.y).toBeCloseTo(12);
        expect(footer!.y - (card!.y + card!.height)).toBeCloseTo(12);
        await retry.press('Enter');
        await expect(
          panel.frameLocator('iframe').getByRole('img', { name: 'Daily response time' }),
        ).toBeVisible();
        await expect(retry).toHaveCount(0);
      });
    });
  }
}

test('the emitted shell authorizes its exact renderer bytes', async ({ page, request }) => {
  const response = await request.get('/html-preview-renderer.html');
  expect(response.ok()).toBe(true);
  expect(response.headers()['content-security-policy']).toBe(
    "sandbox allow-scripts; frame-ancestors 'self'; base-uri 'none'; form-action 'none'",
  );
  expect(response.headers()['referrer-policy']).toBe('no-referrer');
  expect(response.headers()['cache-control']).toBe('no-store');
  const html = await response.text();
  const scripts = await page.evaluate((markup) => {
    const document = new DOMParser().parseFromString(markup, 'text/html');
    return Array.from(document.querySelectorAll('script'), (script) => script.textContent);
  }, html);
  expect(scripts).toHaveLength(1);
  const [script] = scripts;
  expect(script).toBeTruthy();
  expect(html).toContain(`'sha256-${createHash('sha256').update(script!).digest('base64')}'`);
  expect(html).not.toContain("'unsafe-inline'");
});

test('names the SVG graphic and blocks requests from matching role selectors', async ({
  page,
  baseURL,
  browserName,
}) => {
  let requests = 0;
  const receiver = createServer((_request, response) => {
    requests++;
    response.writeHead(204).end();
  });
  await new Promise<void>((resolve, reject) => {
    receiver.once('error', reject);
    receiver.listen(0, '127.0.0.1', resolve);
  });
  try {
    const address = receiver.address();
    if (!address || typeof address === 'string') throw new Error('Expected a loopback receiver.');
    const probe = `http://127.0.0.1:${address.port}/chart`;
    const chart = `<svg role="img" width="80" height="60">
      <title>Revenue</title><desc>Revenue by quarter</desc>
      <circle cx="40" cy="30" r="20" fill="#167e61"/>
    </svg>`;
    const filteredChart = `<style>
      svg[role="img"] { background-image: url(${probe}); color: rgb(12, 34, 56); }
      svg[role="img"] circle { fill: url(${probe}#paint) #167e61; }
      </style>
      ${chart.replace('<svg role="img"', '<svg role="img" onload="document.body.dataset.chartHandlerRan = true"')}`;
    await page.addInitScript(() => {
      document.addEventListener('securitypolicyviolation', (event) => {
        if (event.effectiveDirective === 'img-src')
          document.documentElement.setAttribute('data-chart-img-blocked', 'true');
      });
    });
    await setupHtmlPreview(page, baseURL!, [
      [
        'chart.html',
        Buffer.from(
          `<style>svg { display: block; }</style>${chart}${chart.replace(' role="img"', '')}`,
        ),
      ],
      ['filtered-chart.html', Buffer.from(filteredChart)],
    ]);
    await page.goto('/agents/agt_contract');
    await openDelivery(page, 'chart.html');
    const panel = page.getByRole('complementary', { name: 'Deliverable preview' });
    const frame = panel.frameLocator('iframe');
    const graphic = frame
      .getByRole('img', { name: 'Revenue' })
      .and(frame.locator('svg[role="img"]'));
    await expect(graphic).toBeVisible();
    await expect(graphic.locator('desc')).toHaveText('Revenue by quarter');
    const centers = await frame.locator('svg').evaluateAll((charts) =>
      charts.map((chart) => {
        const { x, y, width, height } = chart.getBoundingClientRect();
        return { x: Math.round(x + width / 2), y: Math.round(y + height / 2) };
      }),
    );
    const png = (await panel.locator('iframe').screenshot({ scale: 'css' })).toString('base64');
    const pixels = await page.evaluate(
      async ({ png, centers }) => {
        const image = new Image();
        image.src = 'data:image/png;base64,' + png;
        await image.decode();
        const canvas = document.createElement('canvas');
        canvas.width = image.naturalWidth;
        canvas.height = image.naturalHeight;
        const context = canvas.getContext('2d')!;
        context.drawImage(image, 0, 0);
        return centers.map(({ x, y }) =>
          [...context.getImageData(x + 1, y + 1, 1, 1).data].slice(0, 3),
        );
      },
      { png, centers },
    );
    expect(pixels).toEqual([
      [22, 126, 97],
      [22, 126, 97],
    ]);
    await expect(panel.getByText(warning)).toHaveCount(0);
    await panel.getByRole('button', { name: 'Close preview' }).click();

    await openDelivery(page, 'filtered-chart.html');
    await expect(graphic).toBeVisible();
    await expect(graphic).toHaveCSS('color', 'rgb(12, 34, 56)');
    if (browserName === 'chromium')
      await expect(frame.locator('html')).toHaveAttribute('data-chart-img-blocked', 'true');
    await expect(frame.locator('[onload], [data-chart-handler-ran]')).toHaveCount(0);
    await expect(panel.getByText(warning)).toBeVisible();
    expect(requests).toBe(0);
  } finally {
    await new Promise<void>((resolve) => receiver.close(() => resolve()));
  }
});
