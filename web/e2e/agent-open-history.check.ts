import { test, expect, type Page } from '@playwright/test';
import { openingHistory } from './agent-open-history.fixture';
import { bindOpeningBuild } from './agent-open-binding';
import { PerformanceObserver } from './ui-performance-observer';

for (const byteBound of [false, true]) {
  test(`LOCAL complete opening ${byteBound ? '4MiB-trimmed' : '205-row'} history`, async ({
    page,
    baseURL,
  }, info) => {
    const recordBinding = await bindOpeningBuild(page);
    const history = await openingHistory(page, baseURL!, byteBound);
    const observed = new PerformanceObserver(page);
    const loadingActivity = page
      .getByRole('main')
      .getByText('Loading conversation activity.', { exact: true });
    try {
      await observed.delay();
      observed.begin('open');
      await page.goto('/agents/agt_contract', { waitUntil: 'domcontentloaded' });
      await history.waiting;
      await expect(page.getByText('Previous recorded answer', { exact: true })).toBeVisible();
      await expect(loadingActivity).toBeVisible();
      expect(history.pages).toHaveLength(1);
      expect(history.pages[0]!.count).toBe(byteBound ? 7 : 200);
      observed.mark('previewWhileHistoryPending');
      history.release();
      await expect(loadingActivity).toHaveCount(0);
      await expect(page.getByText('Recorded history request', { exact: true })).toBeVisible();
      await expect(page.getByText('Previous recorded answer', { exact: true })).toBeVisible();
      const input = page.getByRole('textbox', { name: 'Message', exact: true });
      await input.fill('Unsent complete-history check');
      await expect(page.getByRole('button', { name: 'Send message', exact: true })).toBeEnabled();
      await page.evaluate(
        () =>
          new Promise<void>((resolve) =>
            requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
          ),
      );
      await expect(loadingActivity).toHaveCount(0);
      await expect(page.getByText('Previous recorded answer', { exact: true })).toBeVisible();
      await expect(page.getByRole('button', { name: 'Send message', exact: true })).toBeEnabled();
      observed.mark('openingComplete');
      expect(history.pages).toHaveLength(2);
      expect(history.pages.reduce((sum, item) => sum + item.count, 0)).toBe(history.through);
      expect(history.fixture.writes).toEqual([]);
      expect(history.fixture.errors).toEqual([]);
      expect(history.fixture.boundary.unexpected).toEqual([]);
      expect(observed.errors).toEqual([]);
      await info.attach('history-completion', {
        contentType: 'application/json',
        body: JSON.stringify(
          {
            through: history.through,
            pages: history.pages,
            completeMs: observed.marks.openingComplete! - observed.marks.openStart!,
            scope:
              'Compiled local behavior; continuation deliberately held; no latency acceptance.',
          },
          null,
          2,
        ),
      });
    } finally {
      history.release();
      try {
        await recordBinding(info);
        await observed.save(info);
      } finally {
        await history.fixture.close(page);
      }
    }
  });
}

test('LOCAL an idle live head applies the selected model before the next history page', async ({
  page,
  baseURL,
}) => {
  const history = await openingHistory(page, baseURL!, false);
  const selected = { model: 'fast', reasoning_effort: 'high', permission_mode: 'autonomous' };
  const draft = 'Use the selected model.';
  const patches: unknown[] = [];
  let confirm!: () => void;
  const confirmation = new Promise<void>((resolve) => {
    confirm = resolve;
  });
  try {
    await page.route('**/api/v1/agents/agt_contract/models', (route) =>
      route.fulfill({
        json: { models: [{ id: selected.model, label: 'Fast model', available: true }] },
      }),
    );
    await page.route('**/api/agent-manager/v1/agents/agt_contract/settings', async (route) => {
      if (route.request().method() === 'PATCH') {
        patches.push(route.request().postDataJSON());
        await confirmation;
        return route.fulfill({ json: { ...selected, pending: false } });
      }
      return route.fulfill({ json: { ...selected, model: 'gpt-6', pending: false } });
    });
    await page.goto('/agents/agt_contract', { waitUntil: 'domcontentloaded' });
    await history.waiting;
    await expect.poll(() => history.fixture.streams.size).toBe(1);
    const input = page.getByRole('textbox', { name: 'Message', exact: true });
    await input.fill(draft);
    await page.getByRole('button', { name: /^Model and reasoning effort:/ }).click();
    await page.getByRole('radio', { name: 'Fast model' }).check();
    await page.keyboard.press('Escape');
    await expect
      .poll(() => patches, { message: 'Idle head admits the PATCH while older history is pending' })
      .toEqual([selected]);
    const send = page.getByRole('button', { name: 'Send message', exact: true });
    const glyph = send.locator('svg');
    await expect(glyph).toHaveCSS('animation-name', 'none');
    await send.click();
    const prompt = page.getByRole('article').getByText(draft, { exact: true });
    // The model has to be saved first. Until then the press only shows that it was taken.
    await expect(send).toHaveAttribute('aria-busy', 'true');
    await expect(send).toBeDisabled();
    await expect(glyph).toHaveCSS('animation-name', /button-spin/);
    await expect(page.getByText('Draft only', { exact: true })).toHaveCount(0);
    await input.press('Enter');
    await expect(input).toHaveValue(draft);
    await expect(prompt).toHaveCount(0);
    expect(history.fixture.writes).toEqual([]);
    expect(patches).toEqual([selected]);
    confirm();
    await expect(prompt).toBeVisible();
    await expect(prompt).toHaveCount(1);
    await expect(input).toHaveValue('');
    await expect
      .poll(() => history.fixture.writes.map((write) => write.body.input))
      .toEqual([draft]);
    expect(history.pages).toHaveLength(1);
    history.release();
    await expect(page.getByText('Previous recorded answer', { exact: true })).toBeVisible();
    await expect(
      page.getByRole('main').getByText('Loading conversation activity.', { exact: true }),
    ).toHaveCount(0);
    expect(history.pages.reduce((sum, page) => sum + page.count, 0)).toBe(history.through);
    expect(patches).toEqual([selected]);
    expect(history.fixture.writes).toHaveLength(1);
  } finally {
    confirm();
    history.release();
    await history.fixture.close(page);
  }
});

const retryMessage = 'Earlier activity could not be loaded. Retrying…';
const viewports = [
  { width: 1440, height: 900 },
  { width: 390, height: 844 },
  { width: 720, height: 450 },
  { width: 195, height: 422 },
];

async function historyAnchors(page: Page) {
  const anchors = [
    page.locator('[data-agent-toolbar]'),
    page.getByRole('link', { name: /^Sandbox/ }),
    page.locator('.agent-surface__conversation'),
    page.locator('.agent-composer'),
  ];
  return Promise.all(
    anchors.map(async (anchor) => {
      const box = await anchor.boundingBox();
      if (!box) throw new Error('Conversation layout anchor is missing');
      return box;
    }),
  );
}

function expectStableAnchors(
  initial: Awaited<ReturnType<typeof historyAnchors>>,
  current: Awaited<ReturnType<typeof historyAnchors>>,
) {
  for (const [index, name] of ['toolbar', 'Sandbox link', 'conversation', 'composer'].entries()) {
    const start = initial[index]!;
    const end = current[index]!;
    for (const dimension of ['x', 'y', 'width', 'height'] as const) {
      expect(
        Math.abs(start[dimension] - end[dimension]),
        `${name} ${dimension} drift`,
      ).toBeLessThanOrEqual(1);
    }
  }
}

for (const viewport of viewports) {
  for (const theme of ['light', 'dark']) {
    for (const textSize of ['medium', 'large']) {
      test(`LOCAL history feedback fits ${viewport.width}x${viewport.height} ${theme} ${textSize}`, async ({
        page,
        baseURL,
      }, info) => {
        if (!baseURL) throw new Error('The opening-history fixture requires a preview URL');
        await page.setViewportSize(viewport);
        const ordinaryMotion = viewport.width === 390 && theme === 'dark' && textSize === 'large';
        await page.emulateMedia({ reducedMotion: ordinaryMotion ? 'no-preference' : 'reduce' });
        await page.addInitScript(
          ({ theme, textSize }) => {
            localStorage.setItem('cma:appearance', theme);
            localStorage.setItem('cma:system-text-size', textSize);
          },
          { theme, textSize },
        );
        const history = await openingHistory(page, baseURL, false);
        let failContinuation!: () => void;
        const hold = new Promise<void>((resolve) => {
          failContinuation = resolve;
        });
        let continuationRequested!: () => void;
        const requested = new Promise<void>((resolve) => {
          continuationRequested = resolve;
        });
        let refused = false;
        await page.route('**/api/v2/agents/agt_contract/events/snapshot**', async (route) => {
          const url = new URL(route.request().url());
          if (!refused && url.searchParams.has('page_cursor')) {
            refused = true;
            continuationRequested();
            await hold;
            return route.fulfill({
              status: 503,
              contentType: 'application/problem+json',
              json: { title: 'Temporarily unavailable', status: 503 },
            });
          }
          if (refused && !url.searchParams.has('page_cursor')) history.pages.length = 0;
          return route.fallback();
        });
        const loading = page.getByRole('main').getByText('Loading conversation activity.', {
          exact: true,
        });
        const notice = page.locator('p.agent-surface__history-notice[data-presence]');
        const previousAnswer = page.getByText('Previous recorded answer', { exact: true });
        const emptyStage = page.locator('.conversation-empty');
        try {
          await page.goto('/agents/agt_contract', { waitUntil: 'domcontentloaded' });
          await requested;
          await expect(previousAnswer).toBeVisible();
          await expect(loading).toBeVisible();
          await expect(loading.locator('..')).toHaveClass(/\bsr-only\b/);
          await expect(emptyStage).toHaveCount(0);
          await page.evaluate(() => document.fonts.ready);
          const initial = await historyAnchors(page);
          await page.screenshot({
            path: info.outputPath(`history-loading-${viewport.width}-${theme}-${textSize}.png`),
          });

          failContinuation();
          await expect(notice).toHaveText(retryMessage);
          await expect(notice).toBeInViewport({ ratio: 1 });
          await expect(page.locator('[data-live-announcer] [aria-live="polite"]')).toContainText(
            retryMessage,
          );
          await expect(emptyStage).toHaveCount(0);
          const feedback = await notice.evaluate((paragraph) => {
            const region = paragraph.parentElement;
            if (!region) throw new Error('History feedback reservation is missing');
            const rect = paragraph.getBoundingClientRect();
            const slot = region.getBoundingClientRect();
            const range = document.createRange();
            range.selectNodeContents(paragraph);
            const lines = new Set(Array.from(range.getClientRects(), (line) => line.y));
            return {
              top: rect.top,
              bottom: rect.bottom,
              reservedTop: slot.top,
              reservedBottom: slot.bottom,
              overflow: getComputedStyle(region).overflowY,
              scrollHeight: region.scrollHeight,
              clientHeight: region.clientHeight,
              lines: lines.size,
            };
          });
          const retry = await historyAnchors(page);
          expect(feedback.top).toBeGreaterThanOrEqual(feedback.reservedTop);
          expect(feedback.bottom).toBeLessThanOrEqual(feedback.reservedBottom);
          expect(feedback.overflow).toBe('visible');
          expect(feedback.scrollHeight).toBe(feedback.clientHeight);
          expect(feedback.bottom).toBeLessThanOrEqual(retry[2]!.y);
          expect(feedback.bottom).toBeLessThanOrEqual(retry[3]!.y);
          if (viewport.width === 195) expect(feedback.lines).toBeGreaterThan(1);
          if (viewport.width === 1440 || viewport.width === 390)
            expectStableAnchors(initial, retry);
          expect(
            await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth),
          ).toBe(true);
          await page.screenshot({
            path: info.outputPath(`history-retry-${viewport.width}-${theme}-${textSize}.png`),
          });

          const draft = page.getByRole('textbox', { name: 'Message', exact: true });
          const send = page.getByRole('button', { name: 'Send message', exact: true });
          await draft.fill('Unsent history recovery draft');
          await expect(send).toBeEnabled();
          await history.waiting;
          history.release();
          if (ordinaryMotion) {
            await expect(notice).toHaveAttribute('data-presence', 'exiting');
            await expect(notice).toHaveAttribute('inert', '');
            await expect(notice).toHaveAttribute('aria-hidden', 'true');
            await expect(notice).toBeEmpty();
          }
          await expect(page.getByRole('main').getByText(retryMessage, { exact: true })).toHaveCount(
            0,
          );
          await expect(notice).toHaveCount(0);
          await expect(loading).toHaveCount(0);
          await expect(draft).toHaveValue('Unsent history recovery draft');
          await expect(send).toBeEnabled();
          await expect(previousAnswer).toBeVisible();
          const recovered = await historyAnchors(page);
          if (viewport.width === 1440 || viewport.width === 390)
            expectStableAnchors(initial, recovered);
          await previousAnswer.scrollIntoViewIfNeeded();
          await expect(previousAnswer).toBeInViewport();
          await page.screenshot({
            path: info.outputPath(`history-recovered-${viewport.width}-${theme}-${textSize}.png`),
          });
          expect(history.pages.reduce((sum, page) => sum + page.count, 0)).toBe(history.through);
          expect(history.fixture.writes).toEqual([]);
          expect(history.fixture.errors).toEqual([]);
          expect(history.fixture.boundary.unexpected).toEqual([]);
          await info.attach('history-layout', {
            contentType: 'application/json',
            body: JSON.stringify({ initial, retry, recovered, feedback }),
          });
        } finally {
          failContinuation();
          history.release();
          await history.fixture.close(page);
        }
      });
    }
  }
}
