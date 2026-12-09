import { useState } from 'react';
import { act, fireEvent } from '@testing-library/react';
import { renderWithQueryClient as render } from '../../test/query';
import { expect, it, vi } from 'vitest';
import { MeasuredChart } from './MeasuredChart';

function StubChart({
  width,
  height,
  label,
}: {
  readonly width?: number;
  readonly height?: number;
  readonly label?: string;
}) {
  const [hoveredX, setHoveredX] = useState<number | null>(null);
  return (
    <div
      data-testid="stub-chart"
      data-width={width}
      data-height={height}
      data-label={label ?? ''}
      data-hovered-x={hoveredX ?? 'none'}
      onClick={() => setHoveredX(width ? width - 24 : null)}
    />
  );
}

function mockContainerSize(className: string) {
  let width = 0;
  let height = 0;
  let notify: () => void = () => {};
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
        if (target.classList.contains(className)) {
          notify = () => this.callback([], this);
        }
      }
      unobserve() {}
      disconnect = disconnect;
    },
  );
  return {
    resize(nextWidth: number, nextHeight: number) {
      width = nextWidth;
      height = nextHeight;
      act(notify);
    },
    disconnect,
    restore() {
      vi.unstubAllGlobals();
      getWidth.mockRestore();
      getHeight.mockRestore();
    },
  };
}

it('remounts its chart child when measured dimensions change so stale tooltip state resets', () => {
  const env = mockContainerSize('test-chart-plot');
  try {
    const { getByTestId, queryByTestId, rerender, unmount } = render(
      <MeasuredChart className="test-chart-plot">
        <StubChart label="initial" />
      </MeasuredChart>,
    );
    expect(queryByTestId('stub-chart')).toBeNull();

    env.resize(900, 240);
    const desktopChart = getByTestId('stub-chart');
    expect(desktopChart).toHaveAttribute('data-width', '900');
    expect(desktopChart).toHaveAttribute('data-height', '240');

    // Simulate desktop tooltip interaction state inside the chart instance.
    fireEvent.click(desktopChart);
    expect(desktopChart).toHaveAttribute('data-hovered-x', '876');

    // Re-rendering with unchanged dimensions preserves the mounted instance and state.
    rerender(
      <MeasuredChart className="test-chart-plot">
        <StubChart label="updated" />
      </MeasuredChart>,
    );
    expect(getByTestId('stub-chart')).toBe(desktopChart);
    expect(getByTestId('stub-chart')).toHaveAttribute('data-label', 'updated');
    expect(getByTestId('stub-chart')).toHaveAttribute('data-hovered-x', '876');

    // Narrowing to a mobile width remounts the chart with reset interaction state.
    env.resize(315, 240);
    const mobileChart = getByTestId('stub-chart');
    expect(mobileChart).not.toBe(desktopChart);
    expect(mobileChart).toHaveAttribute('data-width', '315');
    expect(mobileChart).toHaveAttribute('data-hovered-x', 'none');

    // Resizing back to desktop width mounts cleanly and accepts new interactions.
    env.resize(900, 240);
    const widenedChart = getByTestId('stub-chart');
    expect(widenedChart).not.toBe(mobileChart);
    fireEvent.click(widenedChart);
    expect(widenedChart).toHaveAttribute('data-hovered-x', '876');

    // Collapsing dimensions unmounts the chart cleanly.
    env.resize(0, 240);
    expect(queryByTestId('stub-chart')).toBeNull();

    unmount();
    expect(env.disconnect).toHaveBeenCalled();
  } finally {
    env.restore();
  }
});

it('preserves a caller-supplied child key alongside measured dimensions', () => {
  const env = mockContainerSize('keyed-chart-plot');
  try {
    const { getByTestId, rerender } = render(
      <MeasuredChart className="keyed-chart-plot">
        <StubChart key="series-a" label="a" />
      </MeasuredChart>,
    );
    env.resize(600, 240);
    const first = getByTestId('stub-chart');
    fireEvent.click(first);
    expect(first).toHaveAttribute('data-hovered-x', '576');

    rerender(
      <MeasuredChart className="keyed-chart-plot">
        <StubChart key="series-b" label="b" />
      </MeasuredChart>,
    );
    const second = getByTestId('stub-chart');
    expect(second).not.toBe(first);
    expect(second).toHaveAttribute('data-label', 'b');
    expect(second).toHaveAttribute('data-hovered-x', 'none');
  } finally {
    env.restore();
  }
});
