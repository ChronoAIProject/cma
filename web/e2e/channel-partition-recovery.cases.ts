import { expect, test } from '@playwright/test';
import type { ActivityConsumer } from '../src/services/useChannelActivity';
import { activityPage, setupActivity } from './redesign-channel.fixture';

const consumers: ActivityConsumer[] = [
  {
    consumer_id: 'default',
    display_name: 'CMA Agent',
    state: 'refused',
    refusal_code: 'partition_agent_unavailable',
    deliveries: [],
  },
  {
    consumer_id: 'csm_aaaaaaaaaaaa',
    display_name: 'Other Agent',
    state: 'refused',
    refusal_code: 'partition_agent_missing',
    deliveries: [],
  },
  {
    consumer_id: 'csm_bbbbbbbbbbbb',
    display_name: 'External Agent',
    state: 'refused',
    refusal_code: 'provider_unavailable',
    deliveries: [],
  },
];

const resetReceipt = {
  consumer_id: 'default',
  transport_conversation_id: 'example-transport',
  reset: {
    binding_id: 'binding-local',
    generation: 1,
    conversation_id: 'example-successor',
    previous_conversation_id: 'example-previous',
    previous_agent_id: 'example-deleted-agent',
    successor_agent_id: 'example-next-agent',
    state: 'reserved',
    incarnation: 1,
  },
};

function inspection(eligible: boolean) {
  return {
    consumer_id: 'default',
    transport_conversation_id: 'example-transport',
    reset_advice: {
      eligible,
      reason: eligible ? null : 'partition_reset_eligibility_unknown',
    },
    assigned_profile_digest: 'assigned',
    desired_profile_drift: {
      profile_digest: 'current',
      prompt: true,
      skills: false,
      model: false,
      service_scope: false,
    },
    mapping: {
      binding_id: 'binding-local',
      generation: 1,
      conversation_id: 'example-previous',
      agent_id: 'example-deleted-agent',
      state: 'ready',
      agent_status: 'deleted',
    },
  };
}

export function registerUncertainPartitionResetCase() {
  test('LOCAL partition recovery after a lost response retries the original request', async ({
    page,
    baseURL,
  }) => {
    const { view, boundary, state, browserErrors } = await setupActivity(
      page,
      baseURL!,
      'light',
      activityPage(consumers),
    );
    const routedPartition = '**/api/event-gateway/v1/channels/channel-local/partition';
    const writes: { key: string | undefined; body: unknown }[] = [];
    await page.route(routedPartition + '?*', (route) => route.fulfill({ json: inspection(true) }));
    await page.route(routedPartition + '/resets', (route) => {
      const request = route.request();
      writes.push({ key: request.headers()['idempotency-key'], body: request.postDataJSON() });
      return writes.length === 1 ? route.abort('failed') : route.fulfill({ json: resetReceipt });
    });
    await view
      .getByRole('region', { name: 'Response and delivery for CMA Agent' })
      .getByRole('button', { name: 'Inspect partition' })
      .press('Enter');
    const recovery = view
      .getByRole('group')
      .filter({ has: page.getByText('Partition recovery', { exact: true }) });
    await recovery.getByRole('textbox', { name: 'Exact partition key' }).fill('demo');
    await recovery.getByRole('button', { name: 'Inspect partition' }).press('Enter');
    await recovery.getByRole('button', { name: 'Reset deleted partition' }).press('Enter');
    await recovery.getByRole('button', { name: 'Confirm reset' }).press('Enter');

    await expect(recovery.getByText(/A previous reset is awaiting confirmation/)).toBeVisible();
    const retry = recovery.getByRole('button', { name: 'Retry original reset' });
    expect(writes).toEqual([
      {
        key: expect.any(String),
        body: {
          partition_key: 'demo',
          expected_version: 3,
          expected_agent_id: 'example-deleted-agent',
        },
      },
    ]);
    await retry.press('Enter');
    await expect(recovery.getByText(/successor Agent is reserved/)).toBeVisible();
    await expect(retry).toHaveCount(0);
    expect(writes).toEqual([writes[0], writes[0]]);
    expect(state.writes).toEqual([]);
    expect(boundary.unexpected).toEqual([]);
    expect(browserErrors).toEqual([]);
  });
}

export function registerChannelPartitionRecoveryCases() {
  for (const theme of ['light', 'dark'] as const) {
    for (const width of [390, 1600]) {
      test(`LOCAL partition recovery ${width}px ${theme}`, async ({ page, baseURL }, info) => {
        await page.setViewportSize({ width, height: 900 });
        const { view, state, boundary, browserErrors } = await setupActivity(
          page,
          baseURL!,
          theme,
          activityPage(consumers),
        );
        const calls: string[] = [];
        let refuseReset = true;
        let eligible = false;
        let releaseReset!: () => void;
        const pendingReset = new Promise<void>((resolve) => {
          releaseReset = resolve;
        });
        await page.route('**/api/event-gateway/v1/channels/channel-local/partition?*', (route) => {
          calls.push(route.request().method());
          expect(new URL(route.request().url()).searchParams.get('partition_key')).toBe('demo');
          return route.fulfill({
            json: inspection(eligible),
          });
        });
        await page.route(
          '**/api/event-gateway/v1/channels/channel-local/partition/resets',
          async (route) => {
            calls.push(route.request().method());
            expect(route.request().headers()['idempotency-key']).toBeTruthy();
            expect(route.request().postDataJSON()).toEqual({
              partition_key: 'demo',
              expected_version: 3,
              expected_agent_id: 'example-deleted-agent',
            });
            if (refuseReset) {
              await pendingReset;
              return route.fulfill({
                status: 409,
                json: { code: 'conflict', detail: 'partition_reset_cleanup_pending' },
              });
            }
            return route.fulfill({
              json: resetReceipt,
            });
          },
        );
        await expect(view.getByText(/cannot accept input/).filter({ visible: true })).toBeVisible();
        await expect(view.getByText(/could not be found/).filter({ visible: true })).toBeVisible();
        await expect(
          view.getByText(/provider could not be reached/).filter({ visible: true }),
        ).toBeVisible();
        if (theme === 'dark')
          await expect(page.locator('body')).toHaveAttribute('data-ds-dark-theme');
        else await expect(page.locator('body')).not.toHaveAttribute('data-ds-dark-theme');
        const reason = view.getByRole('region', { name: 'Response and delivery for CMA Agent' });
        const openRecovery = reason.getByRole('button', { name: 'Inspect partition' });
        await openRecovery.press('Enter');
        await expect(view.getByText('Partition recovery', { exact: true })).toBeFocused();
        await expect(view.getByRole('button', { name: 'Reset deleted partition' })).toHaveCount(0);
        await view.getByRole('textbox', { name: 'Exact partition key' }).fill('demo');
        const inspect = view
          .getByRole('group')
          .filter({ has: page.getByText('Partition recovery', { exact: true }) })
          .getByRole('button', { name: 'Inspect partition' });
        await inspect.press('Enter');
        await expect(view.getByText(/assigned to a different profile revision/)).toBeVisible();
        await expect(view.getByText(/could not verify reset eligibility/)).toBeVisible();
        await expect(inspect).toBeFocused();
        await expect(view.getByRole('button', { name: 'Reset deleted partition' })).toHaveCount(0);

        eligible = true;
        await inspect.press('Enter');
        await expect(view.getByText(/mapped Agent is deleted/)).toBeVisible();
        expect(calls).toEqual(['GET', 'GET']);
        const reset = view.getByRole('button', { name: 'Reset deleted partition' });
        await reset.scrollIntoViewIfNeeded();
        await expect(reset).toBeInViewport();
        await expect
          .poll(() => view.evaluate((el) => el.scrollWidth <= el.clientWidth + 1))
          .toBe(true);
        await page.screenshot({
          path: info.outputPath('partition-recovery.png'),
          animations: 'disabled',
        });
        const review = view.getByRole('button', { name: 'Confirm reset' });
        const cancel = view.getByRole('button', { name: 'Keep it' });
        await reset.press('Enter');
        const explanation = /using the current channel profile/;
        await expect(cancel).toBeFocused();
        await expect(view.getByText(explanation)).toBeVisible();
        await expect(cancel).toHaveAccessibleDescription(explanation);
        expect(calls).toEqual(['GET', 'GET']);
        await cancel.press('Enter');
        await expect(reset).toBeFocused();
        await expect(review).toHaveCount(0);
        expect(calls).toEqual(['GET', 'GET']);

        await reset.press('Enter');
        await page.keyboard.press('Tab');
        await expect(review).toBeFocused();
        await expect(review).toHaveAccessibleDescription(explanation);
        const progress = view.getByRole('status').filter({ hasText: 'Resetting partition…' });
        const previousReset = view.getByText(/A previous reset is awaiting confirmation/);
        const retry = view.getByRole('button', { name: 'Retry original reset' });
        try {
          await page.keyboard.press('Enter');
          await expect(inspect).toBeFocused();
          await expect(inspect).toBeDisabled();
          await expect(progress).toBeVisible();
          await expect(previousReset).toHaveCount(0);
          await expect(retry).toHaveCount(0);
          await expect(review).toHaveCount(0);
        } finally {
          releaseReset();
        }
        await expect(view.getByText(/cleanup is still in progress/)).toBeVisible();
        await expect(progress).toHaveCount(0);
        await expect(previousReset).toHaveCount(0);
        await expect(retry).toHaveCount(0);
        await expect(reset).toHaveCount(0);
        await expect(inspect).toBeFocused();
        await page.keyboard.press('Tab');
        await expect(openRecovery).toBeFocused();

        refuseReset = false;
        await inspect.press('Enter');
        await expect(view.getByText(/mapped Agent is deleted/)).toBeVisible();
        await reset.press('Enter');
        await page.keyboard.press('Tab');
        await expect(review).toBeFocused();
        await page.keyboard.press('Enter');
        await expect(view.getByText(/successor Agent is reserved/)).toBeVisible();
        await expect(reset).toHaveCount(0);
        await expect(inspect).toBeFocused();
        await page.keyboard.press('Tab');
        await expect(openRecovery).toBeFocused();
        expect(calls).toEqual(['GET', 'GET', 'POST', 'GET', 'POST']);
        expect(state.writes).toEqual([]);
        expect(boundary.unexpected).toEqual([]);
        expect(browserErrors).toEqual([]);
      });
    }
  }
}
