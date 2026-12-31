import { act, fireEvent, screen, waitFor } from '@testing-library/react';
import { renderWithQueryClient as render } from '../../test/query';
import userEvent from '@testing-library/user-event';
import { useState } from 'react';
import { expect, it, vi } from 'vitest';
import type { UsageFilterOptionsQuery, UsageMetricQuery } from '@cma/client';
import { OpsMetricFilters } from './OpsMetricFilters';
import { utcDateTimeValue } from './CustomRangeFields';
import { MetricsDashboard } from './MetricsDashboard';
import { defaultSelection } from '../../data/usage/model';
import { metricsClient, reportFixture } from './testFixtures';

it('offers only dropdown filters, preserves Custom validation and clears to defaults', async () => {
  const apply = vi.fn();
  render(
    <OpsMetricFilters
      api={metricsClient(true)}
      selection={defaultSelection}
      active
      onApply={apply}
    />,
  );
  expect(screen.queryByRole('textbox')).not.toBeInTheDocument();
  expect(screen.queryByRole('searchbox')).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Apply usage filters' })).not.toBeInTheDocument();
  await userEvent.click(screen.getByRole('button', { name: 'Usage time range' }));
  await userEvent.click(screen.getByRole('option', { name: 'Custom (up to 30 days)' }));
  fireEvent.change(screen.getByLabelText('Usage range from'), {
    target: { value: '2020-01-01T00:00' },
  });
  fireEvent.change(screen.getByLabelText('Usage range to'), {
    target: { value: '2020-03-01T00:00' },
  });
  await screen.findByRole('alert');
  expect(apply).not.toHaveBeenCalled();
  vi.useFakeTimers();
  try {
    const to = screen.getByLabelText('Usage range to');
    fireEvent.change(to, { target: { value: '2020-01-02T00:00' } });
    await act(async () => vi.advanceTimersByTimeAsync(300));
    fireEvent.change(to, { target: { value: '2020-01-03T00:00' } });
    await act(async () => vi.advanceTimersByTimeAsync(349));
    expect(apply).not.toHaveBeenCalled();
    expect(screen.queryByRole('alert')).toBeNull();
    await act(async () => vi.advanceTimersByTimeAsync(1));
    expect(apply).toHaveBeenCalledExactlyOnceWith(
      expect.objectContaining({
        range: 'custom',
        from: utcDateTimeValue('2020-01-01T00:00'),
        to: utcDateTimeValue('2020-01-03T00:00'),
      }),
    );
  } finally {
    vi.useRealTimers();
  }
  await userEvent.click(screen.getByRole('button', { name: 'Clear filters' }));
  expect(apply).toHaveBeenCalledTimes(2);
  expect(apply).toHaveBeenLastCalledWith(defaultSelection);
});
it('narrows Sandbox discovery by owner and starts one report per selection while pending', async () => {
  const api = metricsClient(true);
  api.create.mockImplementation(async (input: UsageMetricQuery) => ({
    ...reportFixture(true),
    query: {
      ...reportFixture(true).query,
      filters: { ...reportFixture(true).query.filters, ...input.filters },
    },
    status: 'pending',
    summary: null,
  }));
  api.options.mockImplementation(async (query: UsageFilterOptionsQuery) => ({
    items:
      query.kind === 'owner'
        ? [{ value: 'owner-two', label: 'Morgan · account reference' }]
        : [{ value: 'sandbox-two', label: 'Research' }],
    next: null,
  }));
  function Dashboard() {
    const [selection, update] = useState(defaultSelection);
    return (
      <MetricsDashboard
        api={api}
        history={{ events: vi.fn() }}
        admin
        selection={selection}
        onSelection={update}
      />
    );
  }
  render(<Dashboard />);
  await screen.findByText('Preparing usage report…');
  await userEvent.click(screen.getByRole('button', { name: 'User: Everyone' }));
  await userEvent.click(
    await screen.findByRole('menuitemradio', { name: 'Morgan · account reference' }),
  );
  await waitFor(() => expect(api.create).toHaveBeenCalledTimes(2));
  expect(api.create.mock.calls[1]![0].filters).toMatchObject({ owner: 'owner-two' });
  expect(api.create.mock.calls[1]![0].filters?.sandbox_id).toBeUndefined();
  await userEvent.click(screen.getByRole('button', { name: 'Sandbox: All Sandboxes' }));
  await screen.findByRole('menuitemradio', { name: 'Research' });
  expect(api.options).toHaveBeenLastCalledWith(
    expect.objectContaining({ kind: 'sandbox', owner: 'owner-two' }),
  );
  expect(api.create).toHaveBeenCalledTimes(2);
  await userEvent.click(screen.getByRole('menuitemradio', { name: 'Research' }));
  await waitFor(() => expect(api.create).toHaveBeenCalledTimes(3));
  expect(api.create).toHaveBeenLastCalledWith(
    expect.objectContaining({
      filters: expect.objectContaining({
        owner: 'owner-two',
        sandbox_id: 'sandbox-two',
        search: '',
      }),
    }),
    expect.anything(),
  );
  expect(api.report).not.toHaveBeenCalled();
  await userEvent.click(screen.getByRole('button', { name: 'Clear filters' }));
  // The exact default key retained its pending admission while the owner and
  // Sandbox selection was active, so clearing filters resumes that report
  // instead of creating a duplicate admission.
  await waitFor(() => expect(api.report).toHaveBeenCalledWith('report-one', expect.anything()), {
    timeout: 2000,
  });
  expect(api.create).toHaveBeenCalledTimes(3);
  expect(api.create.mock.calls[0]![0].filters).not.toHaveProperty('owner');
});

it('switches owners immediately when only the first custom date is filled', async () => {
  const api = metricsClient(true);
  api.options.mockResolvedValue({ items: [{ value: 'next-owner', label: 'Morgan' }], next: null });
  const apply = vi.fn();
  render(
    <OpsMetricFilters
      api={api}
      active
      onApply={apply}
      selection={{ ...defaultSelection, sandbox: 'previous', agent: 'prior', search: 'saved' }}
    />,
  );
  await userEvent.click(screen.getByRole('button', { name: 'Usage time range' }));
  await userEvent.click(screen.getByRole('option', { name: 'Custom (up to 30 days)' }));
  fireEvent.change(screen.getByLabelText('Usage range from'), {
    target: { value: '2020-01-01T00:00' },
  });
  expect(apply).not.toHaveBeenCalled();
  await userEvent.click(screen.getByRole('button', { name: 'User: Everyone' }));
  await userEvent.click(await screen.findByRole('menuitemradio', { name: 'Morgan' }));
  expect(apply).toHaveBeenCalledExactlyOnceWith({ ...defaultSelection, owner: 'next-owner' });
  expect(screen.queryByLabelText('Usage range from')).not.toBeInTheDocument();
});

it('applies a user change before a pending date edit can keep the previous account on screen', async () => {
  const api = metricsClient(true);
  api.options.mockResolvedValue({
    items: [
      { value: 'first-user', label: 'Alex' },
      { value: 'next-user', label: 'Morgan' },
    ],
    next: null,
  });
  const apply = vi.fn();
  const selection = {
    ...defaultSelection,
    owner: 'first-user',
    range: 'custom' as const,
    from: utcDateTimeValue('2020-01-01T00:00'),
    to: utcDateTimeValue('2020-01-02T00:00'),
  };
  render(<OpsMetricFilters api={api} active onApply={apply} selection={selection} />);
  await userEvent.click(await screen.findByRole('button', { name: 'User: Alex' }));
  const option = await screen.findByRole('menuitemradio', { name: 'Morgan' });
  vi.useFakeTimers();
  try {
    fireEvent.change(screen.getByLabelText('Usage range to'), {
      target: { value: '2020-01-03T00:00' },
    });
    expect(apply).not.toHaveBeenCalled();
    fireEvent.click(option);
    expect(apply).toHaveBeenCalledExactlyOnceWith({
      ...selection,
      owner: 'next-user',
      to: utcDateTimeValue('2020-01-03T00:00'),
    });
    await act(async () => vi.advanceTimersByTimeAsync(350));
    expect(apply).toHaveBeenCalledOnce();
  } finally {
    vi.useRealTimers();
  }
});

it.each([' Live', 'Live '])('finds a status with surrounding whitespace %j', async (search) => {
  const actor = userEvent.setup();
  const apply = vi.fn();
  render(
    <OpsMetricFilters
      api={metricsClient(true)}
      selection={defaultSelection}
      active
      onApply={apply}
    />,
  );
  await actor.click(screen.getByRole('button', { name: 'Usage Sandbox status' }));
  await actor.type(screen.getByRole('textbox', { name: 'Search usage sandbox status' }), search);
  await actor.click(screen.getByRole('option', { name: 'Live' }));
  expect(apply).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ status: 'active' }));
});
