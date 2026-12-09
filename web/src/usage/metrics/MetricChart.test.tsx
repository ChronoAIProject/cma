import { act, screen, waitFor, within } from '@testing-library/react';
import { renderWithQueryClient as render } from '../../test/query';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import { MetricChart } from './MetricChart';
import { seriesFixture } from './testFixtures';

it('exposes accessible chart buckets, null gaps, units and ratio of matching totals', async () => {
  const actor = userEvent.setup();
  render(<MetricChart series={seriesFixture('cpu')} capacity={2} />);
  await actor.click(screen.getByText('View CPU chart data'));
  const table = await screen.findByRole('table', { name: 'CPU chart data' });
  expect(within(table).getByRole('cell', { name: '0.5 cores' })).toBeInTheDocument();
  expect(within(table).getAllByRole('cell', { name: 'Unavailable' }).length).toBeGreaterThan(0);
  expect(within(table).getByText('25%')).toBeInTheDocument();
  expect(within(table).getByText(/no measurement/)).toBeInTheDocument();
  expect(screen.getByText(/allocated now 2 cores/)).toBeInTheDocument();
});
it('presents empty cohorts and missing samples distinctly', () => {
  const series = seriesFixture('disk');
  const { rerender } = render(<MetricChart series={{ ...series, lines: [] }} />);
  expect(screen.getByRole('status')).toHaveTextContent('No Sandboxes in this selection.');
  rerender(
    <MetricChart
      series={{
        ...series,
        lines: series.lines.map((line) => ({
          ...line,
          points: line.points.map((point) => ({ ...point, mean: null })),
        })),
      }}
    />,
  );
  expect(screen.getByRole('status')).toHaveTextContent('No measured samples in this range.');
});

it('restores an open chart table and its page after a new report loads', async () => {
  const actor = userEvent.setup();
  const series = seriesFixture('cpu');
  const line = series.lines[0]!;
  const points = Array.from({ length: 105 }, (_, index) => ({
    ...line.points[0]!,
    from: index * 60,
    to: (index + 1) * 60,
  }));
  const initial = { ...series, lines: [{ ...line, points }] };
  const { rerender } = render(<MetricChart series={initial} />);
  await actor.click(screen.getByText('View CPU chart data'));
  await actor.click(await screen.findByRole('button', { name: 'Next chart data' }));
  expect(screen.getByText('Chart data page 2')).toBeVisible();

  rerender(<MetricChart series={undefined} />);
  expect(screen.queryByRole('table')).not.toBeInTheDocument();
  rerender(<MetricChart series={{ ...initial, report_id: 'updated-report' }} />);
  const remounted = screen.getByText('View CPU chart data').closest('details')!;
  const toggled = vi.fn();
  remounted.addEventListener('toggle', toggled);
  await waitFor(() => expect(toggled).toHaveBeenCalled());
  expect(screen.getByText('Chart data page 2')).toBeVisible();
  expect(screen.getByRole('button', { name: 'Previous chart data' })).toBeEnabled();
  await actor.click(screen.getByText('View CPU chart data'));
  await waitFor(() => expect(screen.queryByRole('table')).not.toBeInTheDocument());
  await actor.click(screen.getByText('View CPU chart data'));
  expect(await screen.findByText('Chart data page 1')).toBeVisible();
  await actor.click(screen.getByRole('button', { name: 'Next chart data' }));
  rerender(<MetricChart series={series} />);
  expect(screen.getByText('Chart data page 1')).toBeVisible();
  expect(screen.getByRole('button', { name: 'Previous chart data' })).toBeDisabled();
});

it('waits for both dimensions and restores the chart when its dialog reopens', async () => {
  let width = 0;
  let height = 0;
  let notify: (() => void) | undefined;
  const disconnect = vi.fn();
  const getWidth = vi
    .spyOn(HTMLElement.prototype, 'clientWidth', 'get')
    .mockImplementation(() => width);
  const getHeight = vi
    .spyOn(HTMLElement.prototype, 'clientHeight', 'get')
    .mockImplementation(() => height);
  vi.stubGlobal(
    'ResizeObserver',
    class {
      constructor(private readonly callback: ResizeObserverCallback) {}
      observe(target: Element) {
        if (target.classList.contains('usage-metric-chart__plot')) {
          notify = () => this.callback([], this);
        }
      }
      unobserve() {}
      disconnect = disconnect;
    },
  );
  try {
    const { container, unmount } = render(<MetricChart series={seriesFixture('cpu')} />);
    await waitFor(() => expect(notify).toBeDefined());
    if (!notify) throw new Error('The chart resize observer did not start');
    const plot = container.querySelector('.usage-metric-chart__plot')!;
    expect(plot.querySelector('svg')).toBeNull();

    width = 480;
    act(notify);
    expect(plot.querySelector('svg')).toBeNull();
    height = 240;
    act(notify);
    expect(plot.querySelector('svg')).toHaveAttribute('width', '480');

    width = 0;
    height = 0;
    act(notify);
    expect(plot.querySelector('svg')).toBeNull();

    width = 320;
    height = 240;
    act(notify);
    expect(plot.querySelector('svg')).toHaveAttribute('width', '320');
    unmount();
    expect(disconnect).toHaveBeenCalled();
  } finally {
    vi.unstubAllGlobals();
    getWidth.mockRestore();
    getHeight.mockRestore();
  }
});

it('resets the Recharts tooltip wrapper when resizing from desktop to mobile width', async () => {
  let width = 900;
  const height = 240;
  let notify: () => void = () => {};
  const getWidth = vi
    .spyOn(HTMLElement.prototype, 'clientWidth', 'get')
    .mockImplementation(() => width);
  const getHeight = vi
    .spyOn(HTMLElement.prototype, 'clientHeight', 'get')
    .mockImplementation(() => height);
  vi.stubGlobal(
    'ResizeObserver',
    class {
      constructor(private readonly callback: ResizeObserverCallback) {}
      observe(target: Element) {
        if (target.classList.contains('usage-metric-chart__plot')) {
          notify = () => this.callback([], this);
        }
      }
      unobserve() {}
      disconnect() {}
    },
  );
  try {
    const { container } = render(<MetricChart series={seriesFixture('cpu')} />);
    await waitFor(() =>
      expect(container.querySelector('.recharts-tooltip-wrapper')).toBeInTheDocument(),
    );
    const plot = container.querySelector('.usage-metric-chart__plot')!;
    const desktopWrapper = plot.querySelector<HTMLElement>('.recharts-tooltip-wrapper');
    expect(desktopWrapper).not.toBeNull();
    expect(plot.querySelector('svg')).toHaveAttribute('width', '900');

    // Simulate a desktop-width tooltip transform retained before resize.
    desktopWrapper!.style.transform = 'translate(810px, 126px)';

    width = 315;
    act(notify);
    const mobileWrapper = plot.querySelector<HTMLElement>('.recharts-tooltip-wrapper');
    expect(mobileWrapper).not.toBeNull();
    expect(mobileWrapper).not.toBe(desktopWrapper);
    expect(mobileWrapper!.style.transform).toBe('');
    expect(plot.querySelector('svg')).toHaveAttribute('width', '315');

    width = 900;
    act(notify);
    expect(plot.querySelector('svg')).toHaveAttribute('width', '900');
  } finally {
    vi.unstubAllGlobals();
    getWidth.mockRestore();
    getHeight.mockRestore();
  }
});
