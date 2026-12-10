import { act, fireEvent, screen } from '@testing-library/react';
import { renderWithQueryClient as render } from '../test/query';
import type { WarmPoolList } from '@cma/client';
import { afterEach, expect, it, vi } from 'vitest';
import { WarmPools } from './WarmPools';
import { operatorClient, warmPool } from './testFixtures';

afterEach(() => vi.useRealTimers());

function poolList(overrides: Partial<WarmPoolList> = {}): WarmPoolList {
  return {
    items: [
      warmPool,
      {
        ...warmPool,
        id: 'pool-prev',
        image: 'registry.example/previous-runtime@sha256:' + 'b'.repeat(64),
        current_runtime: false,
      },
    ],
    default_selectable_pool_id: warmPool.id,
    default_cpu_millis: warmPool.cpu_millis,
    default_memory_mib: warmPool.memory_mib,
    default_config_sha256: warmPool.config_sha256,
    default_image: warmPool.image,
    available: true,
    ...overrides,
  };
}

it('keeps focus on Refresh pools and announces loading and settled counts in a persistent polite live region (#4930)', async () => {
  const client = operatorClient();
  let finishRefresh!: (value: WarmPoolList) => void;
  client.admin.listWarmPools.mockResolvedValueOnce(poolList()).mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        finishRefresh = resolve;
      }),
  );

  render(<WarmPools client={client} />);
  await screen.findByRole('table', { name: 'Current runtime pools' });

  const liveRegion = screen.getByRole('status');
  expect(liveRegion).toHaveAttribute('aria-live', 'polite');
  expect(liveRegion).toHaveAttribute('aria-atomic', 'true');
  expect(liveRegion).toHaveTextContent('');

  const refreshButton = screen.getByRole('button', { name: 'Refresh pools' });
  refreshButton.focus();
  expect(refreshButton).toHaveFocus();

  act(() => {
    fireEvent.click(refreshButton);
    fireEvent.click(refreshButton);
  });
  expect(client.admin.listWarmPools).toHaveBeenCalledTimes(2);
  expect(refreshButton).toHaveAttribute('aria-disabled', 'true');
  expect(refreshButton).toHaveAttribute('aria-busy', 'true');
  expect(refreshButton).toHaveFocus();
  expect(screen.getByRole('status')).toBe(liveRegion);
  expect(liveRegion).toHaveTextContent('Refreshing warm pools…');

  await act(async () =>
    finishRefresh(
      poolList({
        items: [
          warmPool,
          { ...warmPool, id: 'pool-2', cpu_millis: 2000, current_runtime: true },
          {
            ...warmPool,
            id: 'pool-prev',
            image: 'registry.example/previous-runtime@sha256:' + 'b'.repeat(64),
            current_runtime: false,
          },
        ],
      }),
    ),
  );

  expect(screen.getByRole('status')).toBe(liveRegion);
  expect(liveRegion).toHaveTextContent('Warm pools updated (1 active, 2 previous).');
  expect(refreshButton).not.toHaveAttribute('aria-disabled');
  expect(refreshButton).not.toHaveAttribute('aria-busy');
  expect(refreshButton).toHaveFocus();
});

it('announces warm pools refresh failure, permits retry, and respects user focus movement (#4930)', async () => {
  const client = operatorClient();
  let rejectFirst!: (reason: unknown) => void;
  let rejectSecond!: (reason: unknown) => void;
  client.admin.listWarmPools
    .mockResolvedValueOnce(poolList())
    .mockImplementationOnce(
      () =>
        new Promise((_, reject) => {
          rejectFirst = reject;
        }),
    )
    .mockImplementationOnce(
      () =>
        new Promise((_, reject) => {
          rejectSecond = reject;
        }),
    );

  render(
    <>
      <WarmPools client={client} />
      <button type="button">Other control</button>
    </>,
  );
  await screen.findByRole('table', { name: 'Current runtime pools' });

  const liveRegion = screen.getByRole('status');
  const refreshButton = screen.getByRole('button', { name: 'Refresh pools' });
  const otherButton = screen.getByRole('button', { name: 'Other control' });

  refreshButton.focus();
  fireEvent.click(refreshButton);
  expect(liveRegion).toHaveTextContent('Refreshing warm pools…');

  await act(async () => rejectFirst(new Error('offline')));
  expect(liveRegion).toHaveTextContent('Warm pools refresh failed.');
  expect(refreshButton).not.toHaveAttribute('aria-disabled');
  expect(refreshButton).toHaveFocus();

  fireEvent.click(refreshButton);
  otherButton.focus();
  expect(otherButton).toHaveFocus();

  await act(async () => rejectSecond(new Error('offline')));
  expect(otherButton).toHaveFocus();
});

it('does not announce or steal focus during background 10-second warm pool polling (#4930)', async () => {
  vi.useFakeTimers();
  const client = operatorClient();
  client.admin.listWarmPools.mockResolvedValue(poolList());

  render(
    <>
      <WarmPools client={client} />
      <button type="button">Other control</button>
    </>,
  );
  await act(async () => {});
  expect(client.admin.listWarmPools).toHaveBeenCalledTimes(1);

  const liveRegion = screen.getByRole('status');
  const otherButton = screen.getByRole('button', { name: 'Other control' });
  otherButton.focus();

  await act(async () => {
    await vi.advanceTimersByTimeAsync(10_000);
  });

  expect(client.admin.listWarmPools).toHaveBeenCalledTimes(2);
  expect(liveRegion).toHaveTextContent('');
  expect(otherButton).toHaveFocus();
});
