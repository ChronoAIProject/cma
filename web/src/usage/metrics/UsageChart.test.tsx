import { render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { UsageChart } from './UsageChart';

vi.mock('./usageChartLibrary', () => {
  throw new Error('Synthetic chart import failure');
});

it('reports a chart load failure while the surrounding report stays usable', async () => {
  render(
    <section aria-label="Usage report">
      <UsageChart className="plot">{() => <svg />}</UsageChart>
      <button type="button">View chart data</button>
    </section>,
  );

  expect(await screen.findByRole('status')).toHaveTextContent('Chart unavailable.');
  expect(screen.getByRole('button', { name: 'View chart data' })).toBeEnabled();
});
