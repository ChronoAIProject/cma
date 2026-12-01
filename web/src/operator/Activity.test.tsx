import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { ApiError, type ActivitySummary } from '@cma/client';
import { Activity } from './Activity';
import { operatorClient, now } from './testFixtures';
import { chooseOptionValue } from '../test/select';

type Page = { items: ActivitySummary[]; next: string | null };
const row = (id: string): ActivitySummary => ({
  id,
  at: now,
  actor: null,
  action: 'read',
  target: { kind: 'resource', id },
  outcome: { status: 'succeeded' },
});
function pending() {
  let resolve!: (page: Page) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<Page>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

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

  it('shows authenticated channel and request ID and reapplies filters from the first page', async () => {
    const client = operatorClient();
    client.admin.listActivitySummary.mockResolvedValue({
      items: [
        {
          ...row('agent-target'),
          actor: 'verified-user',
          channel: 'api',
          method: 'POST',
          route: '/api/v1/agents/{id}/input',
          request_id: '00000000-0000-4000-8000-000000000022',
          http_status: 202,
        },
        {
          ...row('unconfirmed-target'),
          outcome: { status: 'failed', code: 'outcome_unconfirmed' },
        },
      ],
      next: null,
    });
    const user = userEvent.setup();
    render(<Activity client={client} />);
    expect(await screen.findByText('API · client unknown')).toBeVisible();
    expect(screen.getByText('00000000-0000-4000-8000-000000000022')).toBeVisible();
    expect(screen.getByText('POST /api/v1/agents/{id}/input')).toBeVisible();
    expect(screen.getByText('Accepted')).toBeVisible();
    expect(screen.getByText('Work completion unconfirmed')).toBeVisible();
    expect(screen.getByText('Result unconfirmed')).toBeVisible();
    expect(screen.getByRole('columnheader', { name: 'Request result' })).toBeVisible();
    expect(screen.getByRole('columnheader', { name: 'Entry channel' })).toBeVisible();
    expect(screen.getByText(/target may belong to a different owner/)).toBeVisible();
    await chooseOptionValue(user, screen.getByRole('button', { name: 'Entry channel' }), 'api');
    await chooseOptionValue(
      user,
      screen.getByRole('button', { name: 'Request result' }),
      'succeeded',
    );
    fireEvent.change(screen.getByLabelText('Recorded from (SGT)'), {
      target: { value: '2026-11-28T16:00' },
    });
    fireEvent.change(screen.getByLabelText('Recorded before (SGT)'), {
      target: { value: '2026-11-28T17:00' },
    });
    await user.click(screen.getByRole('button', { name: 'Apply filters' }));
    await waitFor(() =>
      expect(client.admin.listActivitySummary).toHaveBeenLastCalledWith(
        expect.objectContaining({
          cursor: undefined,
          channel: 'api',
          result: 'succeeded',
          recordedFrom: '2026-11-28T16:00:00+08:00',
          recordedBefore: '2026-11-28T17:00:00+08:00',
        }),
      ),
    );
  });

  it('announces the cursor position and actual record range through navigation and refresh', async () => {
    const client = operatorClient();
    const firstForward = pending();
    client.admin.listActivitySummary.mockImplementation(async (options) => {
      if (options?.action === 'delete') return { items: [row('filtered')], next: null };
      if (options?.cursor === 'middle') return firstForward.promise;
      if (options?.cursor === 'terminal') return { items: [row('sixth')], next: null };
      return { items: [row('first'), row('second')], next: 'middle' };
    });
    const user = userEvent.setup();
    render(<Activity client={client} />);
    const previous = screen.getByRole('button', { name: 'Previous page' });
    const next = screen.getByRole('button', { name: 'Next page' });
    const position = async (text: string) =>
      waitFor(() => expect(screen.getByRole('status')).toHaveTextContent(text));

    await position('Page 1 · Records 1–2 · More records available');
    expect(previous).toHaveAttribute('aria-disabled', 'true');
    screen.getByRole('button', { name: 'Refresh records' }).focus();
    await user.tab();
    expect(next).toHaveFocus();

    await user.keyboard('{Enter}');
    expect(next).toHaveFocus();
    expect(next).toHaveAttribute('aria-disabled', 'true');
    await user.keyboard('{Enter}');
    expect(client.admin.listActivitySummary).toHaveBeenCalledTimes(2);
    await act(async () =>
      firstForward.resolve({
        items: [row('third'), row('fourth'), row('fifth')],
        next: 'terminal',
      }),
    );
    await position('Page 2 · Records 3–5 · More records available');
    expect(next).toHaveFocus();
    await user.keyboard('{Enter}');
    await position('Page 3 · Records 6–6 · Last page');
    expect(next).toHaveFocus();
    expect(next).toHaveAttribute('aria-disabled', 'true');

    await user.tab({ shift: true });
    expect(previous).toHaveFocus();
    await user.keyboard(' ');
    await position('Page 2 · Records 3–5 · More records available');
    expect(previous).toHaveFocus();
    await user.keyboard('{Enter}');
    await position('Page 1 · Records 1–2 · More records available');
    expect(previous).toHaveFocus();
    expect(previous).toHaveAttribute('aria-disabled', 'true');
    await user.tab();
    expect(next).toHaveFocus();
    await user.keyboard('{Enter}');
    await position('Page 2 · Records 3–5 · More records available');
    await user.click(screen.getByRole('button', { name: 'Refresh records' }));
    await position('Page 2 · Records 3–5 · More records available');
    expect(client.admin.listActivitySummary).toHaveBeenLastCalledWith(
      expect.objectContaining({ cursor: 'middle' }),
    );

    await chooseOptionValue(user, screen.getByLabelText('Activity action'), 'delete');
    await user.click(screen.getByRole('button', { name: 'Apply filters' }));
    await position('Page 1 · Records 1–1 · Last page');
    expect(screen.getByRole('button', { name: 'Previous page' })).toHaveAttribute(
      'aria-disabled',
      'true',
    );
    expect(screen.getByRole('button', { name: 'Next page' })).toHaveAttribute(
      'aria-disabled',
      'true',
    );
  });

  it('finds an older actor on the server before paging and keeps the selection on refresh', async () => {
    const client = operatorClient();
    client.admin.searchActivityActors.mockResolvedValue([
      { subject: 'historical-actor', display_name: 'Historical actor' },
    ]);
    client.admin.listActivitySummary
      .mockResolvedValueOnce({ items: [row('newest')], next: '123:act_next' })
      .mockResolvedValue({
        items: [
          {
            ...row('historical record'),
            actor: 'historical-actor',
            actor_name: 'Historical actor',
          },
        ],
        next: null,
      });
    const user = userEvent.setup();
    render(<Activity client={client} canSearchActors />);
    await screen.findByText('newest');
    await user.type(screen.getByRole('searchbox', { name: 'Find actor by name or ID' }), 'history');
    await waitFor(() =>
      expect(client.admin.searchActivityActors).toHaveBeenCalledWith('history', expect.anything()),
    );
    await chooseOptionValue(user, screen.getByLabelText('Activity actor'), 'historical-actor');
    await user.click(screen.getByRole('button', { name: 'Apply filters' }));
    await screen.findByText('historical record');
    expect(client.admin.listActivitySummary).toHaveBeenCalledTimes(2);
    expect(client.admin.listActivitySummary).toHaveBeenLastCalledWith(
      expect.objectContaining({ cursor: undefined, actor: 'historical-actor' }),
    );
    await user.click(screen.getByRole('button', { name: 'Refresh records' }));
    await waitFor(() => expect(client.admin.listActivitySummary).toHaveBeenCalledTimes(3));
    expect(client.admin.listActivitySummary).toHaveBeenLastCalledWith(
      expect.objectContaining({ cursor: undefined, actor: 'historical-actor' }),
    );
  });

  it('looks up a known actor ID with Activity permission alone', async () => {
    const client = operatorClient();
    const user = userEvent.setup();
    render(<Activity client={client} />);
    await user.type(screen.getByRole('searchbox', { name: 'Find actor by ID' }), 'known-id');
    await chooseOptionValue(user, screen.getByLabelText('Activity actor'), 'known-id');
    await user.click(screen.getByRole('button', { name: 'Apply filters' }));
    await waitFor(() =>
      expect(client.admin.listActivitySummary).toHaveBeenLastCalledWith(
        expect.objectContaining({ cursor: undefined, actor: 'known-id' }),
      ),
    );
    expect(client.admin.searchActivityActors).not.toHaveBeenCalled();
  });

  it('shows seconds and preserves the API order for tied timestamps on refresh', async () => {
    const client = operatorClient();
    const latest = '2026-11-24T02:18:29.123Z';
    const earlier = '2026-11-24T02:18:03.456Z';
    client.admin.listActivitySummary.mockResolvedValue({
      items: [
        { ...row('second-tied'), at: latest },
        { ...row('first-tied'), at: latest },
        { ...row('earlier'), at: earlier },
      ],
      next: null,
    });
    const user = userEvent.setup();
    const { container } = render(<Activity client={client} />);
    await screen.findByText('earlier');
    const times = [...container.querySelectorAll<HTMLTimeElement>('tbody time')];
    expect(times.map((time) => time.dateTime)).toEqual([latest, latest, earlier]);
    expect(times.map((time) => time.title)).toEqual([latest, latest, earlier]);
    expect(times[0]).toHaveTextContent('10:18:29');
    expect(times[2]).toHaveTextContent('10:18:03');
    expect(screen.getByText('Newest recorded first.')).toBeVisible();
    await user.click(screen.getByRole('button', { name: 'Refresh records' }));
    await waitFor(() => expect(screen.getByRole('table')).not.toHaveAttribute('aria-busy'));
    expect(
      Array.from(container.querySelectorAll('tbody code'), (cell) => cell.textContent),
    ).toEqual(['second-tied', 'first-tied', 'earlier']);
  });

  it('requests one bounded first page and retains rows while explicit refresh is pending', async () => {
    const client = operatorClient();
    const held = pending();
    client.admin.listActivitySummary
      .mockResolvedValueOnce({ items: [row('first')], next: null })
      .mockReturnValueOnce(held.promise);
    const user = userEvent.setup();
    render(<Activity client={client} />);
    await screen.findByText('first');
    expect(client.admin.listActivitySummary).toHaveBeenCalledTimes(1);
    expect(client.admin.listActivitySummary).toHaveBeenCalledWith(
      expect.objectContaining({
        limit: 50,
        cursor: undefined,
        actor: undefined,
        action: undefined,
        excludeSuccessfulReads: true,
      }),
    );
    await user.click(screen.getByRole('button', { name: 'Refresh records' }));
    expect(screen.getByText('first')).toBeInTheDocument();
    expect(
      within(screen.getByRole('region', { name: 'Activity' })).getByRole('status'),
    ).toHaveTextContent('Refreshing records');
    expect(screen.getByRole('button', { name: 'Refresh records' })).toBeDisabled();
    await act(async () => held.resolve({ items: [row('fresh')], next: null }));
    expect(screen.queryByText('first')).not.toBeInTheDocument();
    expect(screen.getByText('fresh')).toBeInTheDocument();
    expect(client.admin.listActivitySummary).toHaveBeenCalledTimes(2);
  });

  it('offers successful reads through the explicit Read filter', async () => {
    const client = operatorClient();
    client.admin.listActivitySummary
      .mockResolvedValueOnce({ items: [], next: null })
      .mockResolvedValueOnce({ items: [row('routine read')], next: null });
    const user = userEvent.setup();
    render(<Activity client={client} />);
    await screen.findByText('No records to show in the retained history.');
    const hint = 'Audit events hides successful reads. Choose All actions to include them.';
    expect(screen.getByText(hint)).toBeVisible();
    expect(screen.getByLabelText('Activity action')).toHaveTextContent('Audit events');
    await chooseOptionValue(user, screen.getByLabelText('Activity action'), 'read');
    expect(screen.getByText(hint)).toBeVisible();
    await user.click(screen.getByRole('button', { name: 'Apply filters' }));
    await screen.findByText('routine read');
    expect(screen.queryByText(hint)).not.toBeInTheDocument();
    expect(client.admin.listActivitySummary).toHaveBeenLastCalledWith(
      expect.objectContaining({
        cursor: undefined,
        action: 'read',
        excludeSuccessfulReads: undefined,
      }),
    );
  });

  it('resets cursor on filters and rejects a late abort-resistant page and unmount result', async () => {
    const client = operatorClient();
    const held = pending();
    const final = pending();
    client.admin.listActivitySummary
      .mockResolvedValueOnce({ items: [row('first')], next: '123:act_next' })
      .mockReturnValueOnce(held.promise)
      .mockResolvedValueOnce({ items: [row('filtered')], next: null })
      .mockReturnValueOnce(final.promise);
    const user = userEvent.setup();
    const mounted = render(<Activity client={client} />);
    await screen.findByText('first');
    await user.click(screen.getByRole('button', { name: 'Next page' }));
    const oldSignal = client.admin.listActivitySummary.mock.calls[1]![0]!.signal!;
    await chooseOptionValue(user, screen.getByLabelText('Activity action'), 'delete');
    await user.click(screen.getByRole('button', { name: 'Apply filters' }));
    await screen.findByText('filtered');
    expect(oldSignal.aborted).toBe(true);
    expect(client.admin.listActivitySummary).toHaveBeenLastCalledWith(
      expect.objectContaining({ cursor: undefined, action: 'delete' }),
    );
    await act(async () => held.resolve({ items: [row('stale')], next: '123:act_stale' }));
    expect(screen.queryByText('stale')).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Next page' })).toHaveAttribute(
      'aria-disabled',
      'true',
    );
    await user.click(screen.getByRole('button', { name: 'Refresh records' }));
    const signal = client.admin.listActivitySummary.mock.calls[3]![0]!.signal!;
    mounted.unmount();
    expect(signal.aborted).toBe(true);
    await act(async () => final.resolve({ items: [row('unmounted')], next: null }));
    expect(screen.queryByText('unmounted')).not.toBeInTheDocument();
  });

  it('clears retained rows on permission refusal and retries only explicitly', async () => {
    const client = operatorClient();
    client.admin.listActivitySummary
      .mockResolvedValueOnce({
        items: [{ ...row('protected'), actor: 'protected-actor', actor_name: 'Prior actor' }],
        next: null,
      })
      .mockRejectedValueOnce(new ApiError(403, 'Denied', 'forbidden'))
      .mockResolvedValueOnce({ items: [], next: null });
    const user = userEvent.setup();
    render(<Activity client={client} />);
    await screen.findByText('protected');
    await user.click(screen.getByRole('button', { name: 'Refresh records' }));
    await screen.findByText('This account does not have permission for this operation.');
    expect(screen.queryByText('protected')).not.toBeInTheDocument();
    await user.click(screen.getByLabelText('Activity actor'));
    expect(screen.queryByRole('menuitemradio', { name: 'Prior actor' })).not.toBeInTheDocument();
    expect(screen.queryByText('Prior actor')).not.toBeInTheDocument();
    await user.keyboard('{Escape}');
    expect(client.admin.listActivitySummary).toHaveBeenCalledTimes(2);
    await user.click(screen.getByRole('button', { name: 'Refresh records' }));
    await screen.findByText('No records to show in the retained history.');
    expect(screen.getByRole('status')).toHaveTextContent('Page 1 · 0 records · Last page');
    await waitFor(() => expect(client.admin.listActivitySummary).toHaveBeenCalledTimes(3));
  });

  it('preserves inverted date range values, blocks submission with an alert, and applies once corrected', async () => {
    const client = operatorClient();
    client.admin.listActivitySummary
      .mockResolvedValueOnce({ items: [row('existing-record')], next: null })
      .mockResolvedValueOnce({ items: [row('window-record')], next: null });
    const user = userEvent.setup();
    render(<Activity client={client} />);
    await screen.findByText('existing-record');
    expect(client.admin.listActivitySummary).toHaveBeenCalledTimes(1);

    const from = screen.getByLabelText('Recorded from (SGT)');
    const before = screen.getByLabelText('Recorded before (SGT)');
    const apply = screen.getByRole('button', { name: 'Apply filters' });
    const message = 'Recorded from must be earlier than Recorded before.';

    fireEvent.change(from, { target: { value: '2026-11-30T00:00' } });
    fireEvent.change(before, { target: { value: '2026-11-29T00:00' } });

    expect(from).toHaveValue('2026-11-30T00:00');
    expect(before).toHaveValue('2026-11-29T00:00');
    expect(screen.getByRole('alert')).toHaveTextContent(message);
    for (const input of [from, before]) {
      expect(input).toHaveAttribute('aria-invalid', 'true');
      expect(input).toHaveAccessibleDescription(message);
    }

    await user.click(apply);
    expect(client.admin.listActivitySummary).toHaveBeenCalledTimes(1);
    expect(from).toHaveValue('2026-11-30T00:00');
    expect(before).toHaveValue('2026-11-29T00:00');
    expect(from).toHaveFocus();
    expect(screen.getByRole('alert')).toHaveTextContent(message);
    expect(screen.getByText('existing-record')).toBeVisible();

    fireEvent.change(before, { target: { value: '2026-12-01T00:00' } });
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    for (const input of [from, before]) {
      expect(input).toHaveAttribute('aria-invalid', 'false');
      expect(input).not.toHaveAttribute('aria-describedby');
    }

    await user.click(apply);
    await screen.findByText('window-record');
    expect(client.admin.listActivitySummary).toHaveBeenCalledTimes(2);
    expect(client.admin.listActivitySummary).toHaveBeenLastCalledWith(
      expect.objectContaining({
        cursor: undefined,
        recordedFrom: '2026-11-30T00:00:00+08:00',
        recordedBefore: '2026-12-01T00:00:00+08:00',
      }),
    );
  });

  it('rejects equal date boundaries locally and accepts a one-minute later end boundary', async () => {
    const client = operatorClient();
    client.admin.listActivitySummary
      .mockResolvedValueOnce({ items: [row('existing-record')], next: null })
      .mockResolvedValueOnce({ items: [row('minute-record')], next: null });
    const user = userEvent.setup();
    render(<Activity client={client} />);
    await screen.findByText('existing-record');

    const from = screen.getByLabelText('Recorded from (SGT)');
    const before = screen.getByLabelText('Recorded before (SGT)');
    const apply = screen.getByRole('button', { name: 'Apply filters' });
    const message = 'Recorded from must be earlier than Recorded before.';

    fireEvent.change(from, { target: { value: '2026-11-29T10:00' } });
    fireEvent.change(before, { target: { value: '2026-11-29T10:00' } });
    await user.click(apply);

    expect(client.admin.listActivitySummary).toHaveBeenCalledTimes(1);
    expect(from).toHaveValue('2026-11-29T10:00');
    expect(before).toHaveValue('2026-11-29T10:00');
    expect(from).toHaveFocus();
    expect(screen.getByRole('alert')).toHaveTextContent(message);
    for (const input of [from, before]) {
      expect(input).toHaveAttribute('aria-invalid', 'true');
      expect(input).toHaveAccessibleDescription(message);
    }
    expect(screen.getByText('existing-record')).toBeVisible();

    fireEvent.change(before, { target: { value: '2026-11-29T10:01' } });
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    for (const input of [from, before]) {
      expect(input).toHaveAttribute('aria-invalid', 'false');
      expect(input).not.toHaveAttribute('aria-describedby');
    }

    await user.click(apply);
    await screen.findByText('minute-record');
    expect(client.admin.listActivitySummary).toHaveBeenCalledTimes(2);
    expect(client.admin.listActivitySummary).toHaveBeenLastCalledWith(
      expect.objectContaining({
        cursor: undefined,
        recordedFrom: '2026-11-29T10:00:00+08:00',
        recordedBefore: '2026-11-29T10:01:00+08:00',
      }),
    );
  });

  it('clears date-range validation when one bound is cleared for an open-ended filter', async () => {
    const client = operatorClient();
    client.admin.listActivitySummary
      .mockResolvedValueOnce({ items: [row('initial')], next: null })
      .mockResolvedValueOnce({ items: [row('open-ended')], next: null });
    const user = userEvent.setup();
    render(<Activity client={client} />);
    await screen.findByText('initial');

    const from = screen.getByLabelText('Recorded from (SGT)');
    const before = screen.getByLabelText('Recorded before (SGT)');
    fireEvent.change(from, { target: { value: '2026-11-30T00:00' } });
    fireEvent.change(before, { target: { value: '2026-11-29T00:00' } });
    expect(screen.getByRole('alert')).toBeVisible();

    fireEvent.change(before, { target: { value: '' } });
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    expect(from).toHaveAttribute('aria-invalid', 'false');
    expect(before).toHaveAttribute('aria-invalid', 'false');

    await user.click(screen.getByRole('button', { name: 'Apply filters' }));
    await screen.findByText('open-ended');
    expect(client.admin.listActivitySummary).toHaveBeenLastCalledWith(
      expect.objectContaining({
        cursor: undefined,
        recordedFrom: '2026-11-30T00:00:00+08:00',
        recordedBefore: undefined,
      }),
    );
  });
});
