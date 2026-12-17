import { readFileSync } from 'node:fs';
import { expect, test } from '@playwright/test';
import { activityPage, receipt, responseConsumer, setupActivity } from './redesign-channel.fixture';

const vectors = JSON.parse(
  readFileSync(
    new URL(
      '../../api/crates/cmaeg/tests/fixtures/nyxbot-execution-receipt-vectors-v1.json',
      import.meta.url,
    ),
    'utf8',
  ),
) as {
  accepted_response_id: string;
  cases: Array<{
    name: string;
    observations: Array<{ expected_executor_reference: string | null }>;
  }>;
};

export function registerChannelExecutorReceiptCases() {
  const evidence = vectors.cases.find((item) => item.name === 'replayed_after_takeover')!;
  const expected = evidence.observations[0]!.expected_executor_reference!;
  for (const width of [390, 1600]) {
    for (const theme of ['light', 'dark'] as const) {
      test(`LOCAL NyxBot executor receipt ${width}px ${theme}`, async ({ page, baseURL }, info) => {
        await page.setViewportSize({ width, height: 900 });
        await page.emulateMedia({ colorScheme: theme });
        const consumer = {
          ...responseConsumer,
          provider: 'nyxbot',
          state: 'completed' as const,
          response_id: vectors.accepted_response_id,
          deliveries: [receipt('confirmed')],
        };
        const snapshot = (executionReference: string | null, cursor: string) => ({
          ...activityPage([{ ...consumer, execution_reference: executionReference }]),
          cursor,
        });
        const { view, state, boundary, browserErrors } = await setupActivity(
          page,
          baseURL!,
          theme,
          snapshot(expected, 'receipt-initial'),
        );
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
        const details = view.locator('summary', { hasText: /^Response details$/ });
        await details.press('Enter');
        await expect(details).toBeFocused();
        await expect(view.getByText('Verified NyxBot executor', { exact: true })).toBeVisible();
        await expect(view.getByText(expected, { exact: true })).toBeVisible();
        await expect(view.getByText(consumer.agent_id!, { exact: true })).toBeVisible();
        await expect(view.getByText('Delivery confirmed', { exact: true })).toBeVisible();
        await expect
          .poll(() => view.evaluate((element) => element.scrollWidth <= element.clientWidth + 1))
          .toBe(true);
        await details.scrollIntoViewIfNeeded();
        await page.screenshot({ path: info.outputPath('executor-receipt.png') });

        const refresh = view.getByRole('button', { name: 'Refresh activity' });
        const previousReads = state.reads.length;
        let release!: () => void;
        state.hold = new Promise<void>((resolve) => {
          release = resolve;
        });
        try {
          state.snapshot = snapshot(
            evidence.observations[1]!.expected_executor_reference,
            'receipt-replay',
          );
          await refresh.press('Enter');
          await expect(refresh).toBeDisabled();
          await expect(refresh).toBeFocused();
          await expect.poll(() => state.reads.length).toBe(previousReads + 1);
          await page.keyboard.press('Enter');
          expect(state.reads).toHaveLength(previousReads + 1);
          await expect(view.getByText(expected, { exact: true })).toBeVisible();
        } finally {
          release();
          state.hold = undefined;
        }
        await expect(refresh).toBeEnabled();
        await expect(refresh).toBeFocused();
        await expect(view.getByText(expected, { exact: true })).toHaveCount(1);

        state.snapshot = snapshot(null, 'receipt-absent');
        await refresh.press('Enter');
        await expect(view.getByText('Verified NyxBot executor', { exact: true })).toHaveCount(0);
        await expect(view.getByText(expected, { exact: true })).toHaveCount(0);
        await expect(view.getByText('Delivery confirmed', { exact: true })).toBeVisible();
        await expect(refresh).toBeFocused();
        expect(state.writes).toEqual([]);
        expect(boundary.unexpected).toEqual([]);
        expect(browserErrors).toEqual([]);
      });
    }
  }
}
