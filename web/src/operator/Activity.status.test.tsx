import { act, screen, waitFor } from '@testing-library/react';
import { renderWithQueryClient as render } from '../test/query';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { ApiError, type ActivitySummary } from '@cma/client';
import { Activity } from './Activity';
import { now, operatorClient } from './testFixtures';
import { chooseOptionValue } from '../test/select';

type Page = { items: ActivitySummary[]; next: string | null };

const row = (
  id: string,
  actor: string | null = 'operator-1',
  actorName?: string,
): ActivitySummary => ({
  id,
  at: now,
  actor,
  actor_name: actorName ?? (actor ? 'Morgan Park' : null),
  action: 'update',
  target: { kind: 'resource', id },
  outcome: { status: 'succeeded' },
});

function deferred() {
  let resolve!: (page: Page) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<Page>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

function liveStatus(container: HTMLElement): HTMLElement {
  const node = container.querySelector<HTMLElement>(
    'p.sr-only[role="status"][aria-live="polite"][aria-atomic="true"]',
  );
  expect(node).not.toBeNull();
  return node!;
}

describe('Activity settled-result live announcements (#4918)', () => {
  it('keeps a permanent polite status region mounted across zero, recovered, single, and repeated filters without moving focus', async () => {
    const client = operatorClient();
    const initial = deferred();
    const unmatchedFirst = deferred();
    const recovered = deferred();
    const unmatchedSecond = deferred();
    client.admin.searchActivityActors.mockResolvedValue([]);
    let calls = 0;
    client.admin.listActivitySummary.mockImplementation((options) => {
      calls += 1;
      if (calls === 1) return initial.promise;
      if (options?.actor === '__qa_no_actor_20261130__' && calls === 2)
        return unmatchedFirst.promise;
      if (!options?.actor && calls === 3) return recovered.promise;
      if (options?.actor === '__qa_no_actor_20261130__' && calls === 4)
        return unmatchedSecond.promise;
      return Promise.resolve({ items: [row('single-record')], next: null });
    });

    const user = userEvent.setup();
    const { container } = render(<Activity client={client} canSearchActors />);
    const status = liveStatus(container);
    expect(status).toHaveTextContent('');

    await act(async () => {
      initial.resolve({ items: [row('first'), row('second')], next: 'page-2' });
    });
    expect(status).toHaveTextContent(
      'Showing 2 activity records. Page 1 · Records 1–2 · More records available.',
    );

    const search = screen.getByRole('searchbox', { name: 'Find actor by name or ID' });
    await user.type(search, '__qa_no_actor_20261130__');
    const actorPicker = () => screen.getByRole('button', { name: 'Activity actor' });
    await chooseOptionValue(user, actorPicker(), '__qa_no_actor_20261130__');

    const apply = screen.getByRole('button', { name: 'Apply filters' });
    apply.focus();
    await user.click(apply);
    expect(apply).toHaveFocus();
    // Stale settled text is cleared immediately while the filtered query is in flight.
    expect(status).toHaveTextContent('');
    expect(liveStatus(container)).toBe(status);

    await act(async () => {
      unmatchedFirst.resolve({ items: [], next: null });
    });
    expect(await screen.findByText('No records match these filters.')).toBeVisible();
    expect(status).toHaveTextContent(
      'No activity records match these filters. Page 1 · 0 records · Last page.',
    );
    expect(liveStatus(container)).toBe(status);
    expect(apply).toHaveFocus();
    expect(screen.getByRole('button', { name: 'Previous page' })).toHaveAttribute(
      'aria-disabled',
      'true',
    );
    expect(screen.getByRole('button', { name: 'Next page' })).toHaveAttribute(
      'aria-disabled',
      'true',
    );

    // Selecting All actors and applying clears stale zero-match copy while loading, then announces the recovered count.
    await chooseOptionValue(user, actorPicker(), '');
    apply.focus();
    await user.click(apply);
    expect(apply).toHaveFocus();
    expect(status).toHaveTextContent('');

    await act(async () => {
      recovered.resolve({ items: [row('recovered-1')], next: null });
    });
    expect(await screen.findByText('recovered-1')).toBeVisible();
    expect(status).toHaveTextContent(
      'Showing 1 activity record. Page 1 · Records 1–1 · Last page.',
    );
    expect(liveStatus(container)).toBe(status);
    expect(apply).toHaveFocus();

    // Repeating the unmatched actor query updates the exact same mounted live region again.
    await chooseOptionValue(user, actorPicker(), '__qa_no_actor_20261130__');
    apply.focus();
    await user.click(apply);
    expect(status).toHaveTextContent('');
    await act(async () => {
      unmatchedSecond.resolve({ items: [], next: null });
    });
    expect(await screen.findByText('No records match these filters.')).toBeVisible();
    expect(status).toHaveTextContent(
      'No activity records match these filters. Page 1 · 0 records · Last page.',
    );
    expect(liveStatus(container)).toBe(status);
    expect(apply).toHaveFocus();
  });

  it('announces unfiltered zero results cleanly and clears stale announcements on error', async () => {
    const client = operatorClient();
    client.admin.listActivitySummary
      .mockResolvedValueOnce({ items: [row('initial')], next: null })
      .mockResolvedValueOnce({ items: [], next: null })
      .mockRejectedValueOnce(new ApiError(503, 'Unavailable', 'unavailable'));
    const user = userEvent.setup();
    const { container } = render(<Activity client={client} />);
    const status = liveStatus(container);

    await waitFor(() =>
      expect(status).toHaveTextContent(
        'Showing 1 activity record. Page 1 · Records 1–1 · Last page.',
      ),
    );

    await chooseOptionValue(user, screen.getByLabelText('Activity action'), '');
    await user.click(screen.getByRole('button', { name: 'Apply filters' }));
    await screen.findByText('No records to show in the retained history.');
    expect(status).toHaveTextContent(
      'No activity records to show in the retained history. Page 1 · 0 records · Last page.',
    );

    await user.click(screen.getByRole('button', { name: 'Refresh records' }));
    await screen.findByRole('alert');
    expect(status).toHaveTextContent('');
    expect(liveStatus(container)).toBe(status);
  });

  it.each([
    new DOMException('The read was interrupted', 'AbortError'),
    new ApiError(503, 'Unavailable', 'unavailable'),
  ])('keeps keyboard focus through a failed refresh and a successful retry (%s)', async (error) => {
    const client = operatorClient();
    const failed = deferred();
    const retry = deferred();
    client.admin.listActivitySummary
      .mockResolvedValueOnce({ items: [row('first-record')], next: 'page-2' })
      .mockReturnValueOnce(failed.promise)
      .mockReturnValueOnce(retry.promise);
    const user = userEvent.setup();
    render(<Activity client={client} />);
    await screen.findByText('first-record');

    const refresh = screen.getByRole('button', { name: 'Refresh records' });
    refresh.focus();
    await user.keyboard('{Enter}');
    expect(refresh).toHaveFocus();
    expect(refresh).toHaveAttribute('aria-disabled', 'true');
    expect(refresh.tabIndex).toBe(0);
    await user.keyboard('{Enter}');
    expect(client.admin.listActivitySummary).toHaveBeenCalledTimes(2);

    await act(async () => failed.reject(error));
    expect(screen.getByRole('alert')).toHaveTextContent(
      'Could not load Activity records. Use Refresh records to try again.',
    );
    expect(refresh).toHaveFocus();
    expect(refresh).toBeEnabled();
    expect(screen.queryByText('first-record')).not.toBeInTheDocument();

    await user.keyboard('{Enter}');
    expect(refresh).toHaveFocus();
    expect(refresh).toHaveAttribute('aria-disabled', 'true');
    await act(async () => retry.resolve({ items: [row('restored-record')], next: 'page-2' }));
    expect(await screen.findByText('restored-record')).toBeVisible();
    await waitFor(() => expect(screen.queryByRole('alert')).not.toBeInTheDocument());
    expect(refresh).toHaveFocus();
    await user.tab();
    expect(screen.getByRole('button', { name: 'Next page' })).toHaveFocus();
  });
});
