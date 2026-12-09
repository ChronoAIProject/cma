import { expect, test } from '@playwright/test';
import type { ActivityPage } from '../src/services/useChannelActivity';
import { activityPage, receipt, responseConsumer, setupActivity } from './redesign-channel.fixture';

function multiRowActivityPage(): ActivityPage {
  const sameTimestamp = '2026-11-22T02:24:01Z';
  const sameProducedAt = '2026-11-22T02:25:00Z';
  return {
    cursor: 'multi-row-a11y',
    retention_days: 7,
    limit: 50,
    has_more: false,
    items: [
      {
        event_id: '0195c8a4-b2d0-7000-8000-000000000001',
        kind: 'message',
        source: { type: 'nyxid_relay', platform: 'feishu' },
        actor: {
          id: 'ou_private_sender_alpha',
          display_name: 'Private Sender Alpha',
          kind: 'human',
        },
        conversation: { id: 'conv-alpha', kind: 'group' },
        occurred_at: '2026-11-22T02:24:00Z',
        received_at: sameTimestamp,
        consumers: [
          {
            ...responseConsumer,
            consumer_id: 'default',
            display_name: 'default',
            agent_id: 'agt_row_one',
            response_id: 'private-reply-alpha',
            produced_at: sameProducedAt,
            deliveries: [receipt('confirmed', 'team-alpha')],
          },
        ],
      },
      {
        event_id: '0195c8a4-b2d0-7000-8000-000000000002',
        kind: 'message',
        source: { type: 'nyxid_relay', platform: 'feishu' },
        actor: {
          id: 'ou_private_sender_beta',
          display_name: 'Private Sender Beta',
          kind: 'human',
        },
        conversation: { id: 'conv-beta', kind: 'group' },
        occurred_at: '2026-11-22T02:24:00Z',
        received_at: sameTimestamp,
        consumers: [
          {
            ...responseConsumer,
            consumer_id: 'default',
            display_name: 'default',
            agent_id: 'agt_row_two',
            response_id: 'private-reply-beta',
            produced_at: sameProducedAt,
            deliveries: [receipt('unknown', 'team-beta')],
          },
        ],
      },
      {
        event_id: '550e8400-e29b-41d4-a716-446655440000',
        kind: 'message',
        source: { type: 'nyxid_relay', platform: 'lark' },
        actor: {
          id: 'ou_private_sender_gamma',
          display_name: 'Private Sender Gamma',
          kind: 'human',
        },
        conversation: { id: 'conv-gamma', kind: 'group' },
        occurred_at: '2026-11-22T02:26:00Z',
        received_at: '2026-11-22T02:26:01Z',
        consumers: [
          {
            ...responseConsumer,
            consumer_id: 'default-primary',
            display_name: 'Default',
            agent_id: 'agt_row_three_primary',
            produced_at: null,
            dispatched_at: null,
            deliveries: [],
          },
          {
            ...responseConsumer,
            consumer_id: 'default-secondary',
            display_name: 'Default',
            agent_id: 'agt_row_three_secondary',
            produced_at: null,
            dispatched_at: null,
            deliveries: [],
          },
        ],
      },
    ],
  };
}

export function registerChannelActivityAccessibilityCases() {
  for (const width of [390, 1600]) {
    for (const theme of ['light', 'dark'] as const) {
      test(`LOCAL Activity announces the history boundary at ${width}px in ${theme}`, async ({
        page,
        baseURL,
      }, info) => {
        await page.setViewportSize({ width, height: 900 });
        const { state, view, boundary, browserErrors, setPhase } = await setupActivity(
          page,
          baseURL!,
          theme,
        );
        const history = view.getByRole('status', { name: 'Activity history boundary' });
        const refresh = view.getByRole('button', { name: 'Refresh activity' });
        const end = 'End of available activity. Activity is retained for up to 7 days.';
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
        await expect(history).toHaveText(end);
        await expect(history).toMatchAriaSnapshot(`
          - status "Activity history boundary": ${end}
        `);
        await history.scrollIntoViewIfNeeded();
        await expect(history).toBeInViewport({ ratio: 1 });
        expect(
          await history.evaluate((element) => element.scrollWidth <= element.clientWidth),
        ).toBe(true);
        await history.screenshot({ path: info.outputPath('activity-history-boundary.png') });

        state.snapshot = { ...activityPage(), has_more: true };
        let resume!: () => void;
        state.hold = new Promise<void>((resolve) => {
          resume = resolve;
        });
        await refresh.click();
        try {
          await expect(refresh).toBeDisabled();
          await expect(history).toHaveText(end);
          const details = view.getByLabel(/^Event details for event/);
          await details.focus();
          resume();
          state.hold = undefined;
          await expect(history).toHaveText('The recent activity list is limited.');
          await expect(details).toBeFocused();
          await page.keyboard.press('Enter');
          await expect(details.locator('..')).toHaveAttribute('open', '');
        } finally {
          resume();
        }

        await setPhase('refreshing to empty history');
        state.snapshot = { ...activityPage(), items: [] };
        await refresh.click();
        await expect(history).toHaveText('No events recorded in the last 7 days.');
        await page.evaluate(
          () =>
            new Promise<void>((resolve) => {
              requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
            }),
        );
        expect(browserErrors).toEqual([]);
        expect(boundary.unexpected).toEqual([]);
        expect(boundary.errors).toEqual([]);
        expect(state.writes).toEqual([]);
        expect(boundary.writes).toEqual([]);
      });

      test(`LOCAL Activity keeps future states and explains refusal codes at ${width}px in ${theme}`, async ({
        page,
        baseURL,
      }) => {
        await page.setViewportSize({ width, height: 1000 });
        const known = { ...responseConsumer, deliveries: [receipt('confirmed')] };
        const refusal = {
          ...responseConsumer,
          consumer_id: 'refusal',
          display_name: 'Refused task',
          state: 'refused' as const,
          refusal_code: 'provider_unavailable',
          last_non_admission_code: 'future_admission_reason',
          produced_at: null,
        };
        const confirmed = activityPage([known, refusal]);
        const { state, view } = await setupActivity(page, baseURL!, theme, confirmed);
        await expect(page.locator('html')).toHaveCSS('color-scheme', theme);
        await expect(view.getByText('Delivery confirmed', { exact: true })).toBeVisible();
        const event = confirmed.items[0]!;
        const future = {
          ...responseConsumer,
          consumer_id: 'future',
          display_name: 'Other task',
          state: 'future_consumer_state',
          produced_at: null,
        };
        const mixed = { ...event, consumers: [...event.consumers, future] };
        state.followingSnapshots = [
          { ...confirmed, cursor: 'mixed', items: [mixed] },
          {
            ...confirmed,
            cursor: 'following',
            items: [
              {
                ...mixed,
                consumers: [{ ...known, display_name: 'Confirmed task' }, refusal, future],
              },
            ],
          },
        ];
        const reads = state.reads.length;
        await view.getByRole('button', { name: 'Refresh activity' }).click();
        await expect(view.getByRole('status', { name: '', exact: true })).toHaveText(
          'Live activity',
        );
        await expect(
          view
            .getByRole('region', { name: 'Response and delivery for Confirmed task' })
            .getByText('Delivery confirmed'),
        ).toBeVisible();
        await expect(
          view
            .getByRole('region', { name: 'Response and delivery for Other task' })
            .getByText('Outcome unknown'),
        ).toBeVisible();
        const refused = view.getByRole('region', {
          name: 'Response and delivery for Refused task',
        });
        const details = refused.locator('details');
        await details.locator('summary').press('Enter');
        await expect(details.getByText(/The provider could not be reached/)).toBeVisible();
        await expect(details.getByText('Refusal reason unknown.')).toBeVisible();
        const rawCodes = /provider_unavailable|future_admission_reason|future_consumer_state/;
        await expect(view).not.toContainText(rawCodes);
        const accessibility = await view.ariaSnapshot();
        expect(accessibility).toContain('Refusal reason unknown.');
        expect(accessibility).not.toMatch(rawCodes);
        expect(state.reads).toHaveLength(reads + 1);
        expect(state.writes).toEqual([]);
      });
    }
  }

  test('LOCAL Activity detail disclosures expose unique accessible names and expand independently', async ({
    page,
    baseURL,
  }, info) => {
    const { state, view, boundary, browserErrors } = await setupActivity(page, baseURL!, 'dark');
    state.snapshot = multiRowActivityPage();
    await view.getByRole('button', { name: 'Refresh activity' }).click();
    await expect(view.getByText('0195c8a4-b2d0-7000-8000-000000000001')).toBeVisible();
    await expect(view.getByText('550e8400-e29b-41d4-a716-446655440000')).toBeVisible();

    const eventSummaries = view.locator('summary', { hasText: /^Event details$/ });
    const responseSummaries = view.locator('summary', { hasText: /^Response details$/ });
    await expect(eventSummaries).toHaveCount(3);
    await expect(responseSummaries).toHaveCount(4);

    const eventLabels: string[] = [];
    for (let index = 0; index < 3; index++) {
      const summary = eventSummaries.nth(index);
      await expect(summary).toHaveText('Event details');
      const label = await summary.getAttribute('aria-label');
      expect(label).toBeTruthy();
      expect(label).toMatch(/^Event details /);
      await expect(summary).toHaveAccessibleName(label!);
      eventLabels.push(label!);
    }
    expect(new Set(eventLabels).size).toBe(3);
    expect(eventLabels[0]).toContain('event 0195c8a4-b2d0-7000-8000-000000000001');
    expect(eventLabels[1]).toContain('event 0195c8a4-b2d0-7000-8000-000000000002');
    expect(eventLabels[2]).toContain('event 550e8400');
    expect(eventLabels[2]).not.toContain('550e8400-e29b-41d4-a716-446655440000');

    const responseLabels: string[] = [];
    for (let index = 0; index < 4; index++) {
      const summary = responseSummaries.nth(index);
      await expect(summary).toHaveText('Response details');
      const label = await summary.getAttribute('aria-label');
      expect(label).toBeTruthy();
      expect(label).toMatch(/^Response details /);
      await expect(summary).toHaveAccessibleName(label!);
      responseLabels.push(label!);
    }
    expect(new Set(responseLabels).size).toBe(4);
    expect(responseLabels[2]).toContain('Default (default-primary), event 550e8400');
    expect(responseLabels[3]).toContain('Default (default-secondary), event 550e8400');

    for (const label of [...eventLabels, ...responseLabels]) {
      expect(label).not.toContain('ou_private_sender');
      expect(label).not.toContain('Private Sender');
      expect(label).not.toContain('private-reply');
      expect(label).not.toContain('conv-');
    }

    if (info.project.name === 'chromium') {
      const cdp = await page.context().newCDPSession(page);
      const { nodes } = await cdp.send('Accessibility.getFullAXTree');
      const disclosureNames = nodes
        .filter((node) => !node.ignored && node.role?.value === 'DisclosureTriangle')
        .map((node) => String(node.name?.value ?? ''));
      const axEventNames = disclosureNames.filter((name) => name.startsWith('Event details'));
      const axResponseNames = disclosureNames.filter((name) => name.startsWith('Response details'));
      expect(axEventNames).toEqual(eventLabels);
      expect(axResponseNames).toEqual(responseLabels);
      expect(new Set([...axEventNames, ...axResponseNames]).size).toBe(
        eventLabels.length + responseLabels.length,
      );
      await cdp.detach();
    }

    // Expand one Event details and one Response details disclosure independently.
    await eventSummaries.nth(1).click();
    await expect(eventSummaries.nth(1).locator('..')).toHaveAttribute('open', '');
    await expect(eventSummaries.nth(0).locator('..')).not.toHaveAttribute('open');
    await expect(view.getByText('conv-beta')).toBeVisible();
    await expect(view.getByText('conv-alpha')).not.toBeVisible();

    await responseSummaries.nth(1).focus();
    await page.keyboard.press('Enter');
    await expect(responseSummaries.nth(1).locator('..')).toHaveAttribute('open', '');
    await expect(responseSummaries.nth(0).locator('..')).not.toHaveAttribute('open');
    await expect(view.getByText('agt_row_two')).toBeVisible();
    await expect(view.getByText('agt_row_one')).not.toBeVisible();

    expect(state.writes).toEqual([]);
    expect(browserErrors).toEqual([]);
    expect(boundary.errors).toEqual([]);
    expect(boundary.unexpected).toEqual([]);
    expect(boundary.writes).toEqual([]);
  });
}
