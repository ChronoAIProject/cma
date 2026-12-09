import { fireEvent, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { renderServiceWithQueryClient as render } from '../data/services/test-support';
import { PartitionComparison } from './PartitionComparison';

afterEach(() => vi.unstubAllGlobals());

it.each([
  ['ASCII', 'a'.repeat(8192)],
  ['multibyte UTF-8', '🟦'.repeat(2048)],
])('explains the partition key byte limit for %s and clears the error on correction', (_, key) => {
  const fetcher = vi.fn();
  vi.stubGlobal('fetch', fetcher);
  render(
    <PartitionComparison
      channelId="fixture-channel"
      record="fixture-record"
      subject="fixture-owner"
      version={1}
      active
      consumers={[{ id: 'default', label: 'Default consumer' }]}
      denied={vi.fn()}
    />,
  );
  const input = screen.getByRole('textbox', { name: 'Partition key' });
  const check = screen.getByRole('button', { name: 'Check partition' });
  const error = /Partition key.*8192.*UTF-8/;

  expect(check).toHaveAttribute('aria-disabled', 'true');
  expect(input).not.toHaveAttribute('aria-invalid', 'true');
  expect(screen.queryByText(error)).not.toBeInTheDocument();

  fireEvent.change(input, { target: { value: key } });
  expect(check).toHaveAttribute('aria-disabled', 'false');
  expect(input).not.toHaveAttribute('aria-invalid', 'true');
  expect(screen.queryByText(error)).not.toBeInTheDocument();

  fireEvent.change(input, { target: { value: `${key}a` } });
  expect(check).toHaveAttribute('aria-disabled', 'true');
  expect(screen.getByText(error)).toBeVisible();
  expect(input).toHaveAttribute('aria-invalid', 'true');
  expect(input).toHaveAccessibleDescription(error);
  fireEvent.submit(check.closest('form')!);
  expect(fetcher).not.toHaveBeenCalled();

  fireEvent.change(input, { target: { value: key } });
  expect(check).toHaveAttribute('aria-disabled', 'false');
  expect(input).not.toHaveAttribute('aria-invalid', 'true');
  expect(screen.queryByText(error)).not.toBeInTheDocument();
  expect(input).not.toHaveAccessibleDescription(error);

  fireEvent.change(input, { target: { value: '' } });
  expect(check).toHaveAttribute('aria-disabled', 'true');
  expect(input).not.toHaveAttribute('aria-invalid', 'true');
  expect(screen.queryByText(error)).not.toBeInTheDocument();
});
