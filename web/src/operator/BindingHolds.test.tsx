import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { renderWithQueryClient as render } from '../test/query';
import { afterEach, expect, it, vi } from 'vitest';
import { ApiError, type BindingHoldOverview } from '@cma/client';
import { BindingHolds } from './BindingHolds';
import { Operations } from './Operations';
import { heldBindings } from './bindingHolds.test-support';
import { operatorClient } from './testFixtures';

afterEach(() => vi.useRealTimers());

const principal = { principal: 'operator', cacheKey: 'operator:epoch-1' };

it('keeps runtime reports out of the dashboard until the operator opens Diagnostics', async () => {
  const client = operatorClient();
  client.admin.bindingHolds.mockResolvedValue(heldBindings());
  render(
    <Operations
      client={client}
      capabilities={['read_all_sandboxes']}
      principal={principal}
      bindingDiagnostics
    />,
  );
  await screen.findByRole('heading', { name: 'Allocation overview' });
  const dashboard = screen.getByRole('region', { name: 'Sandbox resource dashboard' });
  expect(within(dashboard).getByRole('heading', { name: 'Allocation overview' })).toBeVisible();
  expect(screen.queryByText('Deferred runtime bindings')).not.toBeInTheDocument();
  expect(client.admin.bindingHolds).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('button', { name: 'Diagnostics' }));
  const dialog = await screen.findByRole('dialog', { name: 'Runtime diagnostics' });
  expect(await within(dialog).findByText('1 Sandbox with deferred bindings')).toBeVisible();
  expect(client.admin.bindingHolds).toHaveBeenCalledTimes(1);
  expect(client.admin.retireSandbox).not.toHaveBeenCalled();
});

it('groups the same Sandbox without adding distinct reporter attempts or exposing owner IDs', async () => {
  const client = operatorClient();
  client.admin.bindingHolds.mockResolvedValue(heldBindings());
  render(<BindingHolds client={client} />);
  expect(await screen.findByText('1 Sandbox with deferred bindings')).toBeVisible();
  expect(screen.getAllByRole('heading', { name: 'Sandbox sbx_observed' })).toHaveLength(1);
  expect(screen.getByText('Alex Chen')).toBeVisible();
  expect(screen.getByText('Name unavailable')).toBeVisible();
  expect(screen.queryByText('private-owner-id')).not.toBeInTheDocument();
  expect(screen.getByText('Concurrent change')).toBeVisible();
  expect(screen.getByText('Retrying at observation time')).toBeVisible();
  expect(screen.getByText('Not recorded')).toBeVisible();
  expect(screen.getByText('1 reporter was unavailable.')).toBeVisible();
  expect(screen.getByText(/2 of 3 reporters responded/)).toBeVisible();
  expect(screen.getByText(/includes only Sandboxes with deferred bindings/)).toBeVisible();
  expect(screen.getByText(/Refreshing does not retry a binding/)).toBeVisible();
  expect(screen.getByText(/2 attempts in this process/)).toBeVisible();
  expect(screen.getByText(/1 attempt in this process/)).toBeVisible();
  expect(screen.getByText(/Reporter observation-a/)).toHaveTextContent('Captured');
  expect(screen.getByText(/Reporter observation-b/)).toHaveTextContent('Captured');
  expect(client.admin.retireSandbox).not.toHaveBeenCalled();
  expect(client.admin.bindingHolds).toHaveBeenCalledTimes(1);
});

it('reports an empty partial observation without declaring a recovered or healthy deployment', async () => {
  const client = operatorClient();
  client.admin.bindingHolds.mockResolvedValue({
    ...heldBindings(),
    observed_sandboxes: 0,
    reports: [],
    unavailable_reporters: 3,
  });
  render(<BindingHolds client={client} />);
  expect(await screen.findByText('0 Sandboxes with deferred bindings')).toBeVisible();
  expect(screen.getByText('No held bindings were observed in the returned samples.')).toBeVisible();
  expect(screen.getByText(/Incomplete observation/)).toBeVisible();
  expect(screen.getByText('3 reporters were unavailable.')).toBeVisible();
  expect(screen.queryByText(/all.*healthy|recovered successfully/i)).not.toBeInTheDocument();
});

it('distinguishes truncation from unavailable reporters when the only reporter responds', async () => {
  const client = operatorClient();
  const sample = heldBindings();
  client.admin.bindingHolds.mockResolvedValue({
    ...sample,
    registered_reporters: 1,
    reports: sample.reports.slice(0, 1),
    unavailable_reporters: 0,
    truncated: true,
  });
  render(<BindingHolds client={client} />);
  expect(await screen.findByText(/1 reporter responded/)).toBeVisible();
  expect(screen.getByText('Incomplete observation')).toBeVisible();
  expect(screen.getByText(/reached a reporting limit/)).toBeVisible();
  expect(screen.queryByText(/reporters? (was|were) unavailable/)).not.toBeInTheDocument();
});

it('identifies an empty reporter registry without claiming full coverage', async () => {
  const client = operatorClient();
  client.admin.bindingHolds.mockResolvedValue({
    ...heldBindings(),
    registered_reporters: 0,
    reports: [],
    observed_sandboxes: 0,
    unavailable_reporters: 0,
  });
  render(<BindingHolds client={client} />);
  expect(await screen.findByText(/No reporters registered/)).toBeVisible();
  expect(screen.getByText('Incomplete observation')).toBeVisible();
  expect(screen.queryByText(/0 of 0|0 (sampled )?reporters/)).not.toBeInTheDocument();
});

it.each([undefined, false])(
  'issues no diagnostic request when advertisement is %s',
  async (bindingDiagnostics) => {
    const client = operatorClient();
    render(
      <Operations
        client={client}
        capabilities={['read_all_sandboxes']}
        principal={principal}
        bindingDiagnostics={bindingDiagnostics}
      />,
    );
    await act(async () => {
      await Promise.resolve();
    });
    expect(screen.getByRole('heading', { name: 'Operations' })).toBeVisible();
    expect(
      screen.queryByRole('region', { name: 'Deferred runtime bindings' }),
    ).not.toBeInTheDocument();
    expect(client.admin.bindingHolds).not.toHaveBeenCalled();
  },
);

it('does not fetch the feature for an unscoped identity or a caller without cross-owner reads', async () => {
  const client = operatorClient();
  const { rerender } = render(
    <Operations client={client} capabilities={['read_all_sandboxes']} bindingDiagnostics />,
  );
  await screen.findByText('Research Sandbox');
  expect(screen.queryByRole('button', { name: 'Diagnostics' })).not.toBeInTheDocument();
  rerender(
    <Operations
      client={client}
      capabilities={['read_activity_log']}
      principal={principal}
      bindingDiagnostics
    />,
  );
  await screen.findByText('Morgan Park');
  expect(screen.queryByRole('button', { name: 'Diagnostics' })).not.toBeInTheDocument();
  expect(client.admin.bindingHolds).not.toHaveBeenCalled();
});

it('drops previous rows during refresh and clears them after a rejected read without showing raw errors', async () => {
  const client = operatorClient();
  client.admin.bindingHolds.mockResolvedValueOnce(heldBindings());
  render(<BindingHolds client={client} />);
  await screen.findByText('1 Sandbox with deferred bindings');
  let reject!: (cause: unknown) => void;
  client.admin.bindingHolds.mockImplementationOnce(
    () =>
      new Promise((_, fail) => {
        reject = fail;
      }),
  );
  const refresh = screen.getByRole('button', { name: 'Refresh binding observations' });
  refresh.focus();
  fireEvent.click(refresh);
  expect(screen.queryByText('Alex Chen')).not.toBeInTheDocument();
  expect(refresh).toHaveFocus();
  expect(refresh).toBeEnabled();
  expect(refresh).toHaveAttribute('aria-busy', 'true');
  expect(refresh).toHaveAttribute('aria-disabled', 'true');
  fireEvent.click(refresh);
  await waitFor(() => expect(client.admin.bindingHolds).toHaveBeenCalledTimes(2));
  await act(async () => reject(new ApiError(503, 'private raw service failure')));
  expect(refresh).toHaveFocus();
  expect(refresh).not.toHaveAttribute('aria-disabled', 'true');
  expect(screen.getByRole('alert')).toHaveTextContent(
    'Runtime binding observations are unavailable.',
  );
  expect(screen.queryByText('private raw service failure')).not.toBeInTheDocument();
  expect(screen.queryByText('0 Sandboxes with deferred bindings')).not.toBeInTheDocument();
});

it('preserves Retry-After without polling or allowing an early explicit refresh', async () => {
  vi.useFakeTimers();
  const client = operatorClient();
  client.admin.bindingHolds.mockRejectedValueOnce(
    new ApiError(503, 'unavailable', undefined, undefined, 2_000),
  );
  render(<BindingHolds client={client} />);
  await act(async () => {
    await Promise.resolve();
  });
  expect(screen.getByRole('button', { name: 'Refresh binding observations' })).toHaveAttribute(
    'aria-disabled',
    'true',
  );
  fireEvent.click(screen.getByRole('button', { name: 'Refresh binding observations' }));
  await act(async () => vi.advanceTimersByTimeAsync(1_999));
  expect(client.admin.bindingHolds).toHaveBeenCalledTimes(1);
  expect(screen.getByRole('button', { name: 'Refresh binding observations' })).toHaveAttribute(
    'aria-disabled',
    'true',
  );
  await act(async () => vi.advanceTimersByTimeAsync(1));
  expect(screen.getByRole('button', { name: 'Refresh binding observations' })).not.toHaveAttribute(
    'aria-disabled',
    'true',
  );
  expect(client.admin.bindingHolds).toHaveBeenCalledTimes(1);
  client.admin.bindingHolds.mockResolvedValueOnce(heldBindings());
  fireEvent.click(screen.getByRole('button', { name: 'Refresh binding observations' }));
  await act(async () => {
    await Promise.resolve();
  });
  expect(client.admin.bindingHolds).toHaveBeenCalledTimes(2);
});

it.each([401, 403])('requires renewed identity after authority refusal %s', async (status) => {
  const client = operatorClient();
  client.admin.bindingHolds.mockRejectedValueOnce(new ApiError(status, 'private authority detail'));
  render(<BindingHolds client={client} />);
  expect(await screen.findByRole('alert')).toHaveTextContent(
    'Current permission could not be confirmed.',
  );
  expect(screen.getByRole('button', { name: 'Refresh binding observations' })).toHaveAttribute(
    'aria-disabled',
    'true',
  );
  expect(screen.queryByText('private authority detail')).not.toBeInTheDocument();
});

it.each([
  { principal: 'new-operator', cacheKey: 'new:epoch-2' },
  { principal: 'operator', cacheKey: 'operator:epoch-2' },
])(
  'rejects a late response after the authenticated generation becomes $cacheKey',
  async (nextPrincipal) => {
    const client = operatorClient();
    let resolve!: (value: BindingHoldOverview) => void;
    client.admin.bindingHolds.mockImplementationOnce(
      () =>
        new Promise((done) => {
          resolve = done;
        }),
    );
    client.admin.bindingHolds.mockResolvedValueOnce({
      ...heldBindings(),
      observed_sandboxes: 0,
      reports: [],
      unavailable_reporters: 3,
    });
    const { rerender } = render(
      <Operations
        client={client}
        capabilities={['read_all_sandboxes']}
        principal={principal}
        bindingDiagnostics
      />,
    );
    expect(client.admin.bindingHolds).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: 'Diagnostics' }));
    await waitFor(() => expect(client.admin.bindingHolds).toHaveBeenCalledTimes(1));
    const signal = client.admin.bindingHolds.mock.calls[0]![0]!.signal!;
    rerender(
      <Operations
        client={client}
        capabilities={['read_all_sandboxes']}
        principal={nextPrincipal}
        bindingDiagnostics
      />,
    );
    expect(signal.aborted).toBe(true);
    expect(screen.queryByRole('dialog', { name: 'Runtime diagnostics' })).toBeNull();
    expect(client.admin.bindingHolds).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole('button', { name: 'Diagnostics' }));
    await screen.findByText('0 Sandboxes with deferred bindings');
    await act(async () => resolve(heldBindings()));
    const panel = screen.getByRole('region', { name: 'Deferred runtime bindings' });
    expect(within(panel).queryByText('Alex Chen')).not.toBeInTheDocument();
    expect(within(panel).queryByText('1 Sandbox with deferred bindings')).not.toBeInTheDocument();
  },
);

it('clears protected rows when the client changes and rejects the previous client response', async () => {
  const previous = operatorClient();
  const next = operatorClient();
  let resolve!: (value: BindingHoldOverview) => void;
  previous.admin.bindingHolds.mockImplementationOnce(
    () =>
      new Promise((done) => {
        resolve = done;
      }),
  );
  next.admin.bindingHolds.mockResolvedValueOnce({
    ...heldBindings(),
    observed_sandboxes: 0,
    reports: [],
    unavailable_reporters: 3,
  });
  const { rerender } = render(<BindingHolds client={previous} />);
  await waitFor(() => expect(previous.admin.bindingHolds).toHaveBeenCalledTimes(1));
  const signal = previous.admin.bindingHolds.mock.calls[0]![0]!.signal!;
  rerender(<BindingHolds client={next} />);
  expect(signal.aborted).toBe(true);
  await screen.findByText('0 Sandboxes with deferred bindings');
  await act(async () => resolve(heldBindings()));
  expect(screen.queryByText('Alex Chen')).not.toBeInTheDocument();
  expect(screen.queryByText('1 Sandbox with deferred bindings')).not.toBeInTheDocument();
});

it.each(['capability', 'advertisement', 'route'])(
  'clears protected rows and cancels reads on %s loss',
  async (change) => {
    const client = operatorClient();
    let resolve!: (value: BindingHoldOverview) => void;
    client.admin.bindingHolds.mockImplementation(
      () =>
        new Promise((done) => {
          resolve = done;
        }),
    );
    const props = {
      client,
      capabilities: ['read_all_sandboxes'] as const,
      principal,
      bindingDiagnostics: true,
    };
    const { rerender, unmount } = render(<Operations {...props} />);
    expect(client.admin.bindingHolds).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: 'Diagnostics' }));
    await waitFor(() => expect(client.admin.bindingHolds).toHaveBeenCalledTimes(1));
    const signal = client.admin.bindingHolds.mock.calls[0]![0]!.signal!;
    if (change === 'route') unmount();
    else
      rerender(
        <Operations
          {...props}
          capabilities={change === 'capability' ? [] : props.capabilities}
          bindingDiagnostics={change !== 'advertisement'}
        />,
      );
    expect(signal.aborted).toBe(true);
    await act(async () => resolve(heldBindings()));
    expect(
      screen.queryByRole('region', { name: 'Deferred runtime bindings' }),
    ).not.toBeInTheDocument();
  },
);

it('retains focus on Refresh binding observations and announces loading and completion in a persistent polite live region (#4930)', async () => {
  const client = operatorClient();
  const initial = heldBindings();
  const updated: BindingHoldOverview = {
    ...initial,
    observed_at: '2026-11-30T14:30:00Z',
    observed_sandboxes: 0,
    reports: [],
    unavailable_reporters: 0,
  };
  let finishRefresh!: (value: BindingHoldOverview) => void;
  client.admin.bindingHolds.mockResolvedValueOnce(initial).mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finishRefresh = resolve;
      }),
  );

  render(<BindingHolds client={client} />);
  await screen.findByText('1 Sandbox with deferred bindings');

  const liveRegion = screen.getByRole('status');
  expect(liveRegion).toHaveAttribute('aria-live', 'polite');
  expect(liveRegion).toHaveAttribute('aria-atomic', 'true');
  expect(liveRegion).toHaveTextContent('');

  const refreshButton = screen.getByRole('button', { name: 'Refresh binding observations' });
  refreshButton.focus();
  expect(refreshButton).toHaveFocus();

  fireEvent.click(refreshButton);
  expect(refreshButton).toHaveAttribute('aria-disabled', 'true');
  expect(screen.getByRole('status')).toBe(liveRegion);
  expect(liveRegion).toHaveTextContent('Refreshing binding observations…');

  await waitFor(() => expect(client.admin.bindingHolds).toHaveBeenCalledTimes(2));
  await act(async () => finishRefresh(updated));

  expect(screen.getByRole('status')).toBe(liveRegion);
  expect(liveRegion).toHaveTextContent(
    /Binding observations updated: 0 held \(0 of 3 reporters, read at .+\)\./,
  );
  expect(refreshButton).toBeEnabled();
  expect(refreshButton).toHaveFocus();
});

it('announces refresh failure without hijacking focus if the user moved elsewhere during binding refresh (#4930)', async () => {
  const client = operatorClient();
  let rejectRefresh!: (reason: unknown) => void;
  client.admin.bindingHolds.mockResolvedValueOnce(heldBindings()).mockImplementationOnce(
    () =>
      new Promise((_, reject) => {
        rejectRefresh = reject;
      }),
  );

  render(
    <>
      <BindingHolds client={client} />
      <button type="button">Other control</button>
    </>,
  );
  await screen.findByText('1 Sandbox with deferred bindings');

  const liveRegion = screen.getByRole('status');
  const refreshButton = screen.getByRole('button', { name: 'Refresh binding observations' });
  const otherButton = screen.getByRole('button', { name: 'Other control' });
  refreshButton.focus();
  fireEvent.click(refreshButton);
  expect(liveRegion).toHaveTextContent('Refreshing binding observations…');

  otherButton.focus();
  expect(otherButton).toHaveFocus();

  await waitFor(() => expect(client.admin.bindingHolds).toHaveBeenCalledTimes(2));
  await act(async () => rejectRefresh(new ApiError(503, 'upstream unavailable')));

  expect(liveRegion).toHaveTextContent('Binding observations refresh failed.');
  expect(screen.getByRole('alert')).toHaveTextContent(
    'Runtime binding observations are unavailable.',
  );
  expect(otherButton).toHaveFocus();
});
