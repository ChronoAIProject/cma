import { screen, within } from '@testing-library/react';
import { renderWithQueryClient as render } from '../test/query';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { Activity } from './Activity';
import { activityRow as row, now, operatorClient } from './testFixtures';

describe('Activity summary pages', () => {
  it('displays the recorded timestamp and labels event time on older rows', async () => {
    const client = operatorClient();
    const recorded = '2026-01-02T03:04:05.123Z';
    client.admin.listActivitySummary.mockResolvedValue({
      items: [{ ...row('recorded-row'), recorded_at: recorded }, row('legacy-row')],
      next: null,
    });
    render(<Activity client={client} />);

    const current = (await screen.findByText('recorded-row')).closest('tr')!;
    const legacy = screen.getByText('legacy-row').closest('tr')!;
    expect(within(current).getByTitle(recorded)).toHaveAttribute('datetime', recorded);
    const eventTime = within(current).getByText('Event time (SGT)');
    expect(eventTime.closest('details')).not.toHaveAttribute('open');
    await userEvent.click(eventTime);
    expect(eventTime.closest('details')).toHaveAttribute('open');
    expect(within(current).getByTitle(now)).toHaveAttribute('datetime', now);
    expect(within(legacy).getByText('Event time (SGT)')).toBeVisible();
    expect(within(legacy).getByTitle(now)).toHaveAttribute('datetime', now);
  });
});
