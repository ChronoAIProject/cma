import { test, expect } from '@playwright/test';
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
    await page.getByRole('button', { name: 'Send message', exact: true }).click();
    const prompt = page.getByRole('article').getByText(draft, { exact: true });
    await expect(prompt).toBeVisible({ timeout: 1000 });
    await expect(prompt).toHaveCount(1);
    await expect(input).toHaveValue('');
    expect(history.fixture.writes).toEqual([]);
    confirm();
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
