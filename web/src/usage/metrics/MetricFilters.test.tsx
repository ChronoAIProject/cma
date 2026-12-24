import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { renderWithQueryClient as render } from '../../test/query';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { MetricFilters } from './MetricFilters';
import { OpsMetricFilters } from './OpsMetricFilters';
import { MetricsNotice } from './MetricsNotice';
import { localDateTimeInput } from './CustomRangeFields';
import { defaultSelection, type Selection } from '../../data/usage/model';
import { metricsClient } from './testFixtures';

const rangeError =
  'From must be earlier than To. Choose a range of up to 30 days, ending no later than now.';
const pendingNotice = 'Changes apply when you select Apply filters.';
const reversed: Selection = {
  ...defaultSelection,
  range: 'custom',
  from: '2020-01-03T00:00:00.000Z',
  to: '2020-01-01T00:00:00.000Z',
};
async function chooseRange(name: string) {
  await userEvent.click(screen.getByRole('button', { name: 'Usage time range' }));
  await userEvent.click(screen.getByRole('option', { name }));
}

it('explains the earliest custom start in local time and accepts the epoch', async () => {
  const onApply = vi.fn();
  render(
    <MetricFilters
      api={metricsClient(false)}
      selection={{
        ...defaultSelection,
        range: 'custom',
        from: '1969-12-31T23:59:00.000Z',
        to: '1970-01-02T00:00:00.000Z',
      }}
      admin={false}
      active
      onApply={onApply}
    />,
  );
  const from = screen.getByLabelText('Usage range from');
  const to = screen.getByLabelText('Usage range to');
  const earliest = new Intl.DateTimeFormat('en-SG', {
    dateStyle: 'medium',
    timeStyle: 'short',
    hourCycle: 'h23',
  }).format(0);
  fireEvent.submit(screen.getByRole('form', { name: 'Usage filters' }));
  expect(from).toHaveFocus();
  expect(from).toHaveAccessibleDescription(`From must be on or after ${earliest} (local time).`);
  expect(onApply).not.toHaveBeenCalled();

  fireEvent.change(to, {
    target: { value: localDateTimeInput('1969-12-31T23:58:00.000Z') },
  });
  fireEvent.change(from, { target: { value: localDateTimeInput('1970-01-01T00:00:00.000Z') } });
  expect(from).toHaveAccessibleDescription(rangeError);
  fireEvent.change(to, { target: { value: localDateTimeInput('1970-01-02T00:00:00.000Z') } });
  expect(from).not.toHaveAccessibleDescription();
  await waitFor(() => expect(onApply).toHaveBeenCalledOnce());
  expect(onApply).toHaveBeenCalledExactlyOnceWith(
    expect.objectContaining({ from: '1970-01-01T00:00:00.000Z' }),
  );
});

it('points to the searchable ID in the Sandbox row', () => {
  render(
    <MetricFilters
      api={metricsClient(false)}
      selection={defaultSelection}
      admin={false}
      active
      onApply={vi.fn()}
    />,
  );
  const search = screen.getByRole('searchbox', { name: 'Sandbox name or ID starts with' });
  const hint = 'Open Sandbox details to copy the ID.';
  expect(screen.getByText(hint)).toBeVisible();
  expect(search).toHaveAccessibleDescription(hint);
});

it('debounces personal search and drops admin fields before applying', () => {
  vi.useFakeTimers();
  try {
    const onApply = vi.fn();
    render(
      <MetricFilters
        api={metricsClient(false)}
        selection={{ ...defaultSelection, owner: 'other', runtime: 'unavailable' }}
        admin={false}
        active
        onApply={onApply}
      />,
    );
    const search = screen.getByRole('searchbox', { name: 'Sandbox name or ID starts with' });
    fireEvent.change(search, { target: { value: 'a' } });
    act(() => vi.advanceTimersByTime(200));
    fireEvent.change(search, { target: { value: 'alpha' } });
    act(() => vi.advanceTimersByTime(349));
    expect(onApply).not.toHaveBeenCalled();
    act(() => vi.advanceTimersByTime(1));
    expect(onApply).toHaveBeenCalledExactlyOnceWith({ ...defaultSelection, search: 'alpha' });
    expect(screen.queryByRole('button', { name: 'Usage Sandbox status' })).toBeNull();
    expect(screen.queryByLabelText('Usage runtime version')).toBeNull();
  } finally {
    vi.useRealTimers();
  }
});

it('clears an outstanding search without reapplying it and keeps the sort order', () => {
  vi.useFakeTimers();
  try {
    const onApply = vi.fn();
    const selection = {
      ...defaultSelection,
      sandbox: 'sample',
      agent: 'child',
      order: 'asc' as const,
    };
    render(
      <MetricFilters
        api={metricsClient(false)}
        selection={selection}
        admin={false}
        active
        onApply={onApply}
      />,
    );
    fireEvent.change(screen.getByRole('searchbox'), { target: { value: 'unused' } });
    fireEvent.click(screen.getByRole('button', { name: 'Clear filters' }));
    act(() => vi.advanceTimersByTime(500));
    expect(onApply).toHaveBeenCalledExactlyOnceWith({
      ...defaultSelection,
      order: selection.order,
    });
  } finally {
    vi.useRealTimers();
  }
});

describe.each(['owner', 'operations'] as const)('%s range validation', (surface) => {
  function setup(selection = defaultSelection) {
    const api = metricsClient(surface === 'operations');
    const onApply = vi.fn();
    const view = (value: Selection) =>
      surface === 'owner' ? (
        <MetricFilters api={api} selection={value} admin={false} active onApply={onApply} />
      ) : (
        <OpsMetricFilters api={api} selection={value} active onApply={onApply} />
      );
    return { ...render(view(selection)), api, onApply, view };
  }

  it.each([
    ['Last hour', '1h'],
    ['Last 24 hours', '24h'],
    ['Last 7 days', '7d'],
    ['Last 30 days', '30d'],
  ] as const)('clears invalid Custom feedback when choosing %s', async (preset, range) => {
    const f = setup();
    expect(screen.queryByText(pendingNotice)).not.toBeInTheDocument();
    await chooseRange('Custom (up to 30 days)');
    fireEvent.change(screen.getByLabelText('Usage range from'), {
      target: { value: '2020-01-03T00:00' },
    });
    fireEvent.change(screen.getByLabelText('Usage range to'), {
      target: { value: '2020-01-01T00:00' },
    });
    expect(screen.getByRole('alert')).toHaveTextContent(rangeError);
    expect(f.onApply).not.toHaveBeenCalled();
    await chooseRange(preset);
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Usage time range' })).toHaveTextContent(preset);
    expect(screen.queryByText(pendingNotice)).toBeNull();
    expect(f.onApply).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ range }));
    f.rerender(f.view(f.onApply.mock.calls[0]![0] as Selection));
    f.onApply.mockClear();
    expect(f.api.create).not.toHaveBeenCalled();
    await chooseRange('Custom (up to 30 days)');
    expect(screen.getByRole('alert')).toHaveTextContent(rangeError);
    expect(f.onApply).not.toHaveBeenCalled();
    fireEvent.change(screen.getByLabelText('Usage range to'), {
      target: { value: '2020-01-04T00:00' },
    });
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    await waitFor(() => expect(f.onApply).toHaveBeenCalledOnce());
    expect(f.onApply).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ range: 'custom' }));
    const applied = f.onApply.mock.calls[0]![0] as Selection;
    expect(Date.parse(applied.to)).toBeGreaterThan(Date.parse(applied.from));
    f.rerender(f.view(applied));
    expect(screen.queryByText(pendingNotice)).not.toBeInTheDocument();
  });

  it('keeps keyboard focus on the date correction and describes the error until valid', async () => {
    const f = setup(reversed);
    const from = screen.getByLabelText('Usage range from');
    const to = screen.getByLabelText('Usage range to');
    expect(screen.queryByRole('button', { name: 'Apply usage filters' })).toBeNull();
    from.focus();
    expect(from).toHaveFocus();
    for (const date of [from, to]) {
      expect(date).toHaveAttribute('aria-invalid', 'true');
      expect(date).toHaveAccessibleDescription(rangeError);
    }

    to.focus();
    fireEvent.change(to, { target: { value: '2020-01-02T00:00' } });
    expect(to).toHaveAccessibleDescription(rangeError);
    expect(screen.getByRole('alert')).toHaveTextContent(rangeError);
    expect(to).toHaveFocus();
    expect(f.onApply).not.toHaveBeenCalled();

    fireEvent.change(to, { target: { value: '2020-01-04T00:00' } });
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    for (const date of [from, to]) {
      expect(date).not.toHaveAttribute('aria-invalid');
      expect(date).not.toHaveAccessibleDescription();
    }
    await waitFor(() => expect(f.onApply).toHaveBeenCalledOnce());
    expect(to).toHaveFocus();
    expect(f.onApply).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ range: 'custom' }));
  });

  it('preserves errors across unrelated renders and edits, then resets on external selection changes', async () => {
    const f = setup(reversed);
    f.rerender(f.view(reversed));
    expect(screen.getByRole('alert')).toHaveTextContent(rangeError);
    if (surface === 'owner')
      fireEvent.change(screen.getByRole('searchbox', { name: 'Sandbox name or ID starts with' }), {
        target: { value: 'research' },
      });
    else {
      await userEvent.click(screen.getByRole('button', { name: 'Usage Sandbox status' }));
      await userEvent.click(screen.getByRole('option', { name: 'Live' }));
    }
    expect(screen.getByRole('alert')).toHaveTextContent(rangeError);
    expect(f.onApply).not.toHaveBeenCalled();
    f.rerender(f.view({ ...defaultSelection, range: '7d' }));
    expect(screen.getByRole('button', { name: 'Usage time range' })).toHaveTextContent(
      'Last 7 days',
    );
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    expect(screen.queryByText(pendingNotice)).not.toBeInTheDocument();
    expect(f.onApply).not.toHaveBeenCalled();
  });

  it.each([
    ['empty', '', '2020-01-02T00:00:00.000Z'],
    ['future', '2099-01-01T00:00:00.000Z', '2099-01-02T00:00:00.000Z'],
    ['over 30 days', '2020-01-01T00:00:00.000Z', '2020-03-01T00:00:00.000Z'],
    ['unparseable', 'invalid', '2020-01-02T00:00:00.000Z'],
  ])('still refuses %s ranges at the submit boundary', async (_, from, to) => {
    const f = setup({ ...defaultSelection, range: 'custom', from: from!, to: to! });
    const form = screen.getByRole('form', { name: 'Usage filters' });
    // Exercise the submit boundary as well as the native required-input constraint.
    fireEvent.submit(form);
    expect(screen.getByRole('alert')).toHaveTextContent(rangeError);
    expect(screen.getByLabelText('Usage range from')).toHaveAccessibleDescription(rangeError);
    expect(f.onApply).not.toHaveBeenCalled();
  });

  it('range edits clear only local validation and retain independent request failures', async () => {
    const f = setup(reversed);
    render(
      <MetricsNotice
        failure={{
          title: 'Usage unavailable',
          message: 'Report request failed.',
          denied: false,
          expired: false,
        }}
        onRetry={vi.fn()}
      />,
    );
    const form = screen.getByRole('form', { name: 'Usage filters' });
    expect(within(form).getByRole('alert')).toHaveTextContent(rangeError);
    fireEvent.change(screen.getByLabelText('Usage range from'), {
      target: { value: '2019-12-31T00:00' },
    });
    expect(within(form).queryByRole('alert')).not.toBeInTheDocument();
    expect(screen.getByText('Report request failed.')).toBeVisible();
    expect(f.onApply).not.toHaveBeenCalled();
    await waitFor(() => expect(f.onApply).toHaveBeenCalledOnce());
    expect(screen.getByText('Report request failed.')).toBeVisible();
  });
});

describe('usage filter scroll stability stylesheet contract', () => {
  it('stacks filter grids cleanly below 480px and reserves vertical scrollbar gutters', () => {
    const metricsCss = readFileSync(
      resolve(process.cwd(), 'src/usage/metrics/Metrics.css'),
      'utf8',
    );
    const modalCss = readFileSync(resolve(process.cwd(), 'src/ui/Modal.css'), 'utf8');
    const opsCss = readFileSync(resolve(process.cwd(), 'src/operator/Operations.css'), 'utf8');

    expect(metricsCss).not.toMatch(/@container\s*\(max-width:\s*319px\)/);
    expect(metricsCss).toMatch(
      /@container\s*\(max-width:\s*479px\)\s*\{\s*\.usage-metric-filters,\s*\.usage-metric-filters\[data-admin='true'\],\s*\.usage-metric-filters\[data-dropdowns='true'\]\s*\{\s*grid-template-columns:\s*minmax\(0,\s*1fr\);/,
    );
    expect(modalCss).toMatch(/\.usage-dialog\s+\.modal__body\s*\{[^}]*scrollbar-gutter:\s*stable/);
    expect(opsCss).toMatch(/\.operator-scroll\s*\{[^}]*scrollbar-gutter:\s*stable/);
  });
});
