import { act, screen, within } from '@testing-library/react';
import { renderWithQueryClient as render } from '../../test/query';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { MetricTable } from './MetricTable';
import { metricsClient } from './testFixtures';

it('moves focus only when the clipped header loses its sort buttons', async () => {
  let resizeHeader: ResizeObserverCallback | undefined;
  const disconnect = vi.fn();
  vi.stubGlobal(
    'ResizeObserver',
    class {
      constructor(callback: ResizeObserverCallback) {
        resizeHeader = callback;
      }
      observe() {}
      disconnect = disconnect;
    },
  );

  try {
    const onSort = vi.fn();
    const view = render(
      <MetricTable
        api={metricsClient()}
        reportId="report-one"
        sort="name"
        order="asc"
        admin={false}
        active={false}
        measured={false}
        allocationMetric="cpu"
        onAllocationMetricChange={vi.fn()}
        onSort={onSort}
        onDetail={vi.fn()}
        onFailure={vi.fn()}
      />,
    );
    const table = screen.getByRole<HTMLTableElement>('table');
    const header = table.tHead!;
    const observer = () =>
      act(() => {
        expect(resizeHeader).toBeDefined();
        resizeHeader?.([], {} as ResizeObserver);
      });
    const picker = screen.getByRole('button', { name: 'Sort usage inventory' });
    const sortButton = within(table).getByRole('button', { name: 'Sort by Sandbox descending' });
    sortButton.focus();
    await userEvent.keyboard('{Enter}');
    expect(onSort).toHaveBeenCalledExactlyOnceWith('name');

    header.style.setProperty('--usage-header-clipped', '1');
    observer();
    expect(picker).toHaveFocus();
    expect(within(header).queryByRole('button')).not.toBeInTheDocument();
    expect(within(table).getByRole('columnheader', { name: 'Sandbox' })).toHaveAttribute(
      'aria-sort',
      'ascending',
    );

    const direction = screen.getByRole('button', { name: 'Sort descending' });
    direction.focus();
    header.style.removeProperty('--usage-header-clipped');
    observer();
    expect(direction).toHaveFocus();
    expect(within(header).getAllByRole('button')).toHaveLength(4);
    header.style.setProperty('--usage-header-clipped', '1');
    observer();
    expect(direction).toHaveFocus();
    expect(within(header).queryByRole('button')).not.toBeInTheDocument();

    view.unmount();
    expect(disconnect).toHaveBeenCalledOnce();
  } finally {
    vi.unstubAllGlobals();
  }
});
