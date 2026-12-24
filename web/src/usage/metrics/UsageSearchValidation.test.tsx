import { useState } from 'react';
import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { ApiError, type UsageMetricQuery } from '@cma/client';
import { renderWithQueryClient as render } from '../../test/query';
import { MetricsDashboard } from './MetricsDashboard';
import { defaultSelection, type Selection } from '../../data/usage/model';
import type { MetricsClient } from '../../api/usage';
import { metricsClient, reportFixture } from './testFixtures';

function Usage({ api, commit }: { api: MetricsClient; commit: (value: Selection) => void }) {
  const [selection, setSelection] = useState<Selection>({
    ...defaultSelection,
    range: 'custom',
    from: '2026-01-01T00:00:00Z',
    to: '2026-01-02T00:00:00Z',
  });
  return (
    <MetricsDashboard
      api={api}
      history={{ events: vi.fn() }}
      admin={false}
      selection={selection}
      onSelection={(value) => {
        commit(value);
        setSelection(value);
      }}
    />
  );
}

it.each([129, 200])(
  'rejects a %i-character prefix inline and keeps the working report (#5867)',
  async (length) => {
    const user = userEvent.setup();
    const api = metricsClient();
    api.create.mockImplementation(async (query: UsageMetricQuery) => {
      const length = query.filters?.search?.length ?? 0;
      if (length > 128) throw new ApiError(400, 'Invalid search');
      return reportFixture(false, `report-${length}`);
    });
    const commit = vi.fn();
    render(<Usage api={api} commit={commit} />);
    await screen.findByRole('button', { name: 'Research Sandbox' });
    const inventory = screen.getByRole('table', { name: 'Sandbox inventory' });
    const search = screen.getByRole('searchbox', { name: 'Sandbox name or ID starts with' });
    expect(screen.queryByRole('button', { name: 'Apply usage filters' })).toBeNull();
    const reads = api.create.mock.calls.length;
    await user.click(search);
    fireEvent.change(search, { target: { value: 'q'.repeat(length) } });
    expect(api.create).toHaveBeenCalledTimes(reads);
    expect(search).toHaveAttribute('aria-invalid', 'true');
    expect(search).toHaveAccessibleDescription(/128 characters/);
    expect(search).toHaveFocus();
    expect(
      within(screen.getByRole('form', { name: 'Usage filters' })).getByRole('alert'),
    ).toHaveTextContent(/128 characters/);
    expect(inventory).toBeVisible();
    expect(screen.getByRole('button', { name: 'Research Sandbox' })).toBeVisible();
    expect(screen.queryByText('Could not load usage.')).not.toBeInTheDocument();
    await user.keyboard('{Enter}');
    expect(api.create).toHaveBeenCalledTimes(reads);
    fireEvent.change(search, { target: { value: 'q'.repeat(128) } });
    expect(search).not.toHaveAttribute('aria-invalid');
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    await waitFor(() => expect(api.create).toHaveBeenCalledTimes(reads + 1));
    expect(api.create).toHaveBeenLastCalledWith(
      expect.objectContaining({ filters: expect.objectContaining({ search: 'q'.repeat(128) }) }),
      expect.anything(),
    );
    await screen.findByRole('button', { name: 'Research Sandbox' });
    fireEvent.change(search, { target: { value: '' } });
    await waitFor(() =>
      expect(commit).toHaveBeenLastCalledWith(expect.objectContaining({ search: '' })),
    );
    expect(commit).toHaveBeenCalledTimes(2);
    expect(search).toHaveValue('');
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    expect(await screen.findByRole('button', { name: 'Research Sandbox' })).toBeVisible();
  },
);
