import { screen, within } from '@testing-library/react';
import { renderWithQueryClient as render } from '../test/query';
import userEvent from '@testing-library/user-event';
import type { WarmPoolView } from '@cma/client';
import { describe, expect, it } from 'vitest';
import { WarmPools } from './WarmPools';
import { isDrainedHistoricalPool } from './WarmPoolRuntime';
import { operatorClient, warmPool } from './testFixtures';
import { cell } from '../test/warmPoolTestHelpers';

const previousImage = `registry.example/cma-runtime@sha256:${'b'.repeat(64)}`;
const desktopImage = `registry.example/cma-runtime-omarchy@sha256:${'d'.repeat(64)}`;
const previousDesktopImage = `registry.example/cma-runtime-omarchy@sha256:${'e'.repeat(64)}`;

const observedAtMs = Date.UTC(2026, 8, 6, 1, 15, 0);
const retryAfterMs = Date.UTC(2026, 8, 6, 1, 20, 0);

const drainedBase: WarmPoolView = {
  ...warmPool,
  id: 'drained-1',
  image: previousImage,
  current_runtime: false,
  target_replicas: 0,
  ready_replicas: 0,
  provider_target_replicas: 0,
  observed: true,
  status: 'disabled',
  retirement_status: 'drained',
  resource_name: 'cma-wp-drained-1',
  error: null,
};

const barrierFailure = {
  phase: 'retirement',
  reason: 'provider_barrier',
  observed_at_ms: observedAtMs,
  retry_after_ms: retryAfterMs,
};

describe('isDrainedHistoricalPool', () => {
  it.each([
    ['settled disabled with retirement_status drained', drainedBase, true],
    [
      'settled disabled without retirement_status',
      { ...drainedBase, retirement_status: undefined },
      true,
    ],
    ['unobserved pool', { ...drainedBase, observed: false }, false],
    ['non-zero desired replicas', { ...drainedBase, target_replicas: 1 }, false],
    ['unknown ready replicas', { ...drainedBase, ready_replicas: null }, false],
    ['non-zero ready replicas', { ...drainedBase, ready_replicas: 1 }, false],
    ['unknown provider target', { ...drainedBase, provider_target_replicas: undefined }, false],
    ['non-zero provider target', { ...drainedBase, provider_target_replicas: 1 }, false],
    [
      'pending status without retirement_status',
      { ...drainedBase, status: 'pending' as const, retirement_status: undefined },
      false,
    ],
    [
      'pending status even with retirement_status drained',
      { ...drainedBase, status: 'pending' as const, retirement_status: 'drained' as const },
      false,
    ],
    [
      'unavailable status even with retirement_status drained',
      { ...drainedBase, status: 'unavailable' as const, retirement_status: 'drained' as const },
      false,
    ],
    [
      'disabled status with pending retirement_status',
      { ...drainedBase, status: 'disabled' as const, retirement_status: 'pending' as const },
      false,
    ],
    [
      'ready status without drained retirement_status',
      { ...drainedBase, status: 'ready' as const, retirement_status: undefined },
      false,
    ],
    ['pool with error string', { ...drainedBase, error: 'Cleanup blocked' }, false],
    [
      'pool with reconciliation_failure and null error',
      { ...drainedBase, error: null, reconciliation_failure: barrierFailure },
      false,
    ],
  ])('classifies %s as %s', (_label, candidate, expected) => {
    expect(isDrainedHistoricalPool(candidate)).toBe(expected);
  });
});

describe('warm pool previous history separation and diagnostics', () => {
  it('suppresses the warning banner when only cleanly drained 0/0/0/0 previous pools exist', async () => {
    const client = operatorClient();
    const user = userEvent.setup();
    client.admin.listWarmPools.mockResolvedValue({
      items: [{ ...warmPool, current_runtime: true, provider_target_replicas: 3 }, drainedBase],
      default_selectable_pool_id: warmPool.id,
      default_cpu_millis: warmPool.cpu_millis,
      default_memory_mib: warmPool.memory_mib,
      default_config_sha256: warmPool.config_sha256,
      default_image: warmPool.image,
      available: true,
    });

    render(<WarmPools client={client} />);
    await screen.findByRole('table', { name: 'Current runtime pools' });

    expect(screen.queryByText(/Other pools have spare capacity/)).toBeNull();
    expect(screen.queryByText(/Pool history \(/)).toBeNull();

    const retainedSummary = screen.getByText('Retained previous templates (1)');
    expect(retainedSummary.closest('details')).not.toHaveAttribute('open');
    const retainedTable = screen.getByRole('table', {
      name: 'Standard runtime retained previous templates',
    });
    expect(retainedTable).not.toBeVisible();

    await user.click(retainedSummary);
    expect(retainedTable).toBeVisible();
    expect(
      screen.getByText(
        /Spare capacity is at 0\. These templates remain retained while older Sandboxes still reference them/,
      ),
    ).toBeVisible();

    const row = within(retainedTable).getByRole('row', { name: /Warm pool/ });
    expect(within(row).queryByRole('button', { name: /^Disable pool/ })).toBeNull();
    expect(within(row).queryByRole('button', { name: /^Retry now/ })).toBeNull();
    expect(within(cell(row, 'Actions')).getByText('Drained')).toBeVisible();

    await user.click(within(row).getByText('Pool diagnostics'));
    const diagnostics = within(screen.getByRole('dialog', { name: /^Pool diagnostics/ }));
    expect(diagnostics.getByText('cma-wp-drained-1')).toBeVisible();
    expect(diagnostics.getByText('Drained')).toBeVisible();
  });

  it('keeps unknown, pending, and failing previous rows visible with structured diagnostics and next retry time', async () => {
    const client = operatorClient();
    const stuckBarrier: WarmPoolView = {
      ...warmPool,
      id: 'stuck-barrier',
      image: previousImage,
      current_runtime: false,
      cpu_millis: 1000,
      memory_mib: 2048,
      target_replicas: 0,
      ready_replicas: null,
      provider_target_replicas: undefined,
      observed: false,
      status: 'unavailable',
      retirement_status: 'pending',
      resource_name: 'cma-wp-stuck-barrier',
      error: null,
      reconciliation_failure: barrierFailure,
    };
    const pendingRow: WarmPoolView = {
      ...drainedBase,
      id: 'pending-drain',
      cpu_millis: 2000,
      memory_mib: 4096,
      status: 'pending',
      retirement_status: 'pending',
      resource_name: 'cma-wp-pending-drain',
    };
    const unknownProviderTarget: WarmPoolView = {
      ...drainedBase,
      id: 'unknown-provider',
      cpu_millis: 500,
      memory_mib: 1024,
      provider_target_replicas: undefined,
      retirement_status: undefined,
      resource_name: 'cma-wp-unknown-provider',
    };
    client.admin.listWarmPools.mockResolvedValue({
      items: [
        { ...warmPool, current_runtime: true, provider_target_replicas: 3 },
        stuckBarrier,
        pendingRow,
        unknownProviderTarget,
        drainedBase,
      ],
      default_selectable_pool_id: warmPool.id,
      default_cpu_millis: warmPool.cpu_millis,
      default_memory_mib: warmPool.memory_mib,
      default_config_sha256: warmPool.config_sha256,
      default_image: warmPool.image,
      available: true,
    });

    render(<WarmPools client={client} />);
    expect(
      await screen.findByText(/Other pools have spare capacity or need attention/),
    ).toBeVisible();

    const previousSummary = screen.getByText('Pool history (3)');
    expect(previousSummary.closest('details')).toHaveAttribute('open');
    const previousTable = screen.getByRole('table', { name: 'Standard runtime previous pools' });
    expect(previousTable).toBeVisible();

    const stuckRow = within(previousTable).getByRole('row', {
      name: 'Warm pool 1000 millicores / 2048 MiB',
    });
    expect(within(stuckRow).queryByRole('button', { name: /^Disable pool/ })).toBeNull();
    expect(within(stuckRow).getByText('Retiring')).toBeVisible();
    expect(within(stuckRow).getByRole('button', { name: /^Retry now/ })).toBeEnabled();

    const noteRow = stuckRow.nextElementSibling as HTMLElement;
    expect(noteRow).toHaveClass('table__note');
    expect(within(noteRow).getByText(/Reconciliation failed. Next retry/)).toBeVisible();
    expect(noteRow.querySelector('time')).toHaveAttribute(
      'dateTime',
      new Date(retryAfterMs).toISOString(),
    );
    await userEvent.click(within(noteRow).getByRole('button', { name: /^Pool diagnostics/ }));
    const diagnostics = screen.getByRole('dialog', { name: /^Pool diagnostics/ });
    expect(within(diagnostics).getByText('cma-wp-stuck-barrier')).toBeVisible();
    expect(within(diagnostics).getByText('Pending')).toBeVisible();
    expect(within(diagnostics).getByText('retirement')).toBeVisible();
    expect(within(diagnostics).getByText('provider_barrier')).toBeVisible();
    expect(within(diagnostics).getByText('Next retry')).toBeVisible();

    const times = diagnostics.querySelectorAll('time');
    expect(times).toHaveLength(2);
    expect(times[0]).toHaveAttribute('dateTime', new Date(observedAtMs).toISOString());
    expect(times[1]).toHaveAttribute('dateTime', new Date(retryAfterMs).toISOString());

    const pendingTr = within(previousTable).getByRole('row', {
      name: 'Warm pool 2000 millicores / 4096 MiB',
    });
    expect(pendingTr).toBeVisible();
    expect(within(pendingTr).getByText('Retiring')).toBeVisible();

    const unknownTr = within(previousTable).getByRole('row', {
      name: 'Warm pool 500 millicores / 1024 MiB',
    });
    expect(unknownTr).toBeVisible();
    expect(within(unknownTr).queryByRole('button', { name: /^Disable pool/ })).toBeNull();

    const retainedSummary = screen.getByText('Retained previous templates (1)');
    expect(retainedSummary.closest('details')).not.toHaveAttribute('open');
  });

  it('handles non-finite or out-of-range failure timestamps without throwing', async () => {
    const client = operatorClient();
    client.admin.listWarmPools.mockResolvedValue({
      items: [
        {
          ...drainedBase,
          id: 'bad-timestamps',
          error: null,
          reconciliation_failure: {
            phase: 'retirement',
            reason: 'provider_barrier',
            observed_at_ms: Number.NaN,
            retry_after_ms: 1e20,
          },
        },
      ],
      default_selectable_pool_id: warmPool.id,
      default_cpu_millis: warmPool.cpu_millis,
      default_memory_mib: warmPool.memory_mib,
      default_config_sha256: warmPool.config_sha256,
      default_image: warmPool.image,
      available: true,
    });

    render(<WarmPools client={client} />);
    const table = await screen.findByRole('table', { name: 'Standard runtime previous pools' });
    const row = within(table).getByRole('row', { name: /Warm pool/ });
    const noteRow = row.nextElementSibling as HTMLElement;
    expect(noteRow).toHaveClass('table__note');
    await userEvent.click(within(noteRow).getByRole('button', { name: /^Pool diagnostics/ }));
    const diagnostics = screen.getByRole('dialog', { name: /^Pool diagnostics/ });
    expect(within(diagnostics).getByText('provider_barrier')).toBeVisible();
    expect(within(diagnostics).getAllByText('Unknown')).toHaveLength(2);
    expect(diagnostics.querySelectorAll('time')).toHaveLength(0);
  });

  it('keeps Disable pool available for current rows and target > 0 previous rows, with unique table labels across runtimes', async () => {
    const client = operatorClient();
    const user = userEvent.setup();
    const activeCurrentZero: WarmPoolView = {
      ...warmPool,
      id: 'current-zero',
      current_runtime: true,
      target_replicas: 0,
      ready_replicas: 0,
      provider_target_replicas: 0,
      status: 'disabled',
    };
    const previousNonZero: WarmPoolView = {
      ...warmPool,
      id: 'previous-active',
      image: previousImage,
      current_runtime: false,
      cpu_millis: 2000,
      memory_mib: 4096,
      target_replicas: 2,
      ready_replicas: 1,
      provider_target_replicas: 2,
      status: 'pending',
    };
    const desktopActive: WarmPoolView = {
      ...warmPool,
      id: 'desktop-current',
      machine: true,
      image: desktopImage,
      current_runtime: true,
      provider_target_replicas: 3,
    };
    const desktopPreviousActive: WarmPoolView = {
      ...previousNonZero,
      id: 'desktop-prev-active',
      machine: true,
      image: previousDesktopImage,
    };
    const desktopDrained: WarmPoolView = {
      ...drainedBase,
      id: 'desktop-drained',
      machine: true,
      image: previousDesktopImage,
    };
    client.admin.listWarmPools.mockResolvedValue({
      items: [
        activeCurrentZero,
        previousNonZero,
        drainedBase,
        desktopActive,
        desktopPreviousActive,
        desktopDrained,
      ],
      default_selectable_pool_id: null,
      machine_selectable_pool_id: desktopActive.id,
      default_cpu_millis: warmPool.cpu_millis,
      default_memory_mib: warmPool.memory_mib,
      default_config_sha256: warmPool.config_sha256,
      default_image: warmPool.image,
      machine_image: desktopImage,
      machine_config_sha256: warmPool.config_sha256,
      available: true,
    });

    render(<WarmPools client={client} />);
    const standardCurrent = await screen.findByRole('table', { name: 'Current runtime pools' });
    expect(within(standardCurrent).queryByRole('button', { name: /^Disable pool/ })).toBeNull();

    const standardPrevious = screen.getByRole('table', {
      name: 'Standard runtime previous pools',
    });
    await user.click(within(standardPrevious).getByRole('button', { name: /^Disable pool/ }));
    expect(screen.getByRole('dialog', { name: 'Disable warm pool' })).toBeVisible();
    await user.click(screen.getByRole('button', { name: 'Cancel' }));

    const standardSection = screen.getByRole('region', { name: 'Standard runtime' });
    const desktopSection = screen.getByRole('region', { name: 'Shared desktop runtime' });
    await user.click(within(standardSection).getByText('Retained previous templates (2)'));
    await user.click(within(desktopSection).getByText('Retained previous templates (1)'));

    for (const tableName of [
      'Current runtime pools',
      'Standard runtime previous pools',
      'Standard runtime retained previous templates',
      'Shared desktop pool',
      'Shared desktop runtime previous pools',
      'Shared desktop runtime retained previous templates',
    ]) {
      expect(screen.getAllByRole('table', { name: tableName })).toHaveLength(1);
      expect(screen.getByRole('table', { name: tableName })).toBeVisible();
    }
  });
});
