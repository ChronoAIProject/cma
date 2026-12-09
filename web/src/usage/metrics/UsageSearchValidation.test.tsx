import { useState } from 'react';
import { fireEvent, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { ApiError, type UsageMetricQuery } from '@cma/client';
import { renderWithQueryClient as render } from '../../test/query';
import { MetricsDashboard } from './MetricsDashboard';
import { defaultSelection, type MetricsClient, type Selection } from './model';
import { metricsClient, reportFixture } from './testFixtures';

function Usage({ api }: { api: MetricsClient }) {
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
      onSelection={setSelection}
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
    render(<Usage api={api} />);
    await screen.findByRole('button', { name: 'Research Sandbox' });
    const allocation = screen.getByRole('region', { name: 'Allocated resource-hours' });
    const search = screen.getByRole('searchbox', { name: 'Sandbox name or ID starts with' });
    const apply = screen.getByRole('button', { name: 'Apply usage filters' });
    const reads = api.create.mock.calls.length;
    fireEvent.change(search, { target: { value: 'q'.repeat(length) } });
    await user.click(apply);
    expect(api.create).toHaveBeenCalledTimes(reads);
    expect(search).toHaveAttribute('aria-invalid', 'true');
    expect(search).toHaveAccessibleDescription(/128 characters/);
    expect(search).toHaveFocus();
    expect(
      within(screen.getByRole('form', { name: 'Usage filters' })).getByRole('alert'),
    ).toHaveTextContent(/128 characters/);
    expect(allocation).toBeVisible();
    expect(screen.getByRole('button', { name: 'Research Sandbox' })).toBeVisible();
    expect(screen.queryByText('Could not load usage.')).not.toBeInTheDocument();
    await user.click(apply);
    expect(api.create).toHaveBeenCalledTimes(reads);
    fireEvent.change(search, { target: { value: 'q'.repeat(128) } });
    expect(search).not.toHaveAttribute('aria-invalid');
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    await user.click(apply);
    expect(api.create).toHaveBeenLastCalledWith(
      expect.objectContaining({ filters: expect.objectContaining({ search: 'q'.repeat(128) }) }),
      expect.anything(),
    );
    await screen.findByRole('button', { name: 'Research Sandbox' });
    fireEvent.change(search, { target: { value: '' } });
    await user.click(apply);
    expect(search).toHaveValue('');
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    expect(await screen.findByRole('button', { name: 'Research Sandbox' })).toBeVisible();
  },
);
