import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { renderWithQueryClient as render } from '../test/query';
import userEvent from '@testing-library/user-event';
import { ApiError, type WarmPoolView } from '@cma/client';
import { describe, expect, it } from 'vitest';
import { WarmPools } from './WarmPools';
import { operatorClient, warmPool } from './testFixtures';
import { cell } from '../test/warmPoolTestHelpers';

const currentImage = `registry.example/cma-runtime@sha256:${'a'.repeat(64)}`;
const previousImage = `registry.example/cma-runtime@sha256:${'b'.repeat(64)}`;
const desktopImage = `registry.example/cma-runtime-omarchy@sha256:${'d'.repeat(64)}`;
const observedAtMs = Date.UTC(2026, 8, 6, 1, 15, 0);
const retryAfterMs = Date.UTC(2026, 8, 6, 1, 20, 0);
const queuedRetryAfterMs = Date.UTC(2026, 8, 6, 1, 21, 0);

function driftPool(overrides: Partial<WarmPoolView> = {}): WarmPoolView {
  return {
    ...warmPool,
    current_runtime: true,
    observed: false,
    status: 'unavailable',
    error: 'The provider target differs from its recorded capacity.',
    reconciliation_failure: {
      phase: 'reconciliation',
      reason: 'target_watermark_drift',
      observed_at_ms: observedAtMs,
      retry_after_ms: retryAfterMs,
    },
    ...overrides,
  };
}

function listResponse(items: readonly WarmPoolView[], standardId = items[0]!.id) {
  return {
    items: [...items],
    default_selectable_pool_id: standardId,
    machine_selectable_pool_id: items.find((item) => item.machine)?.id ?? null,
    default_cpu_millis: 1000,
    default_memory_mib: 4096,
    default_config_sha256: warmPool.config_sha256,
    default_image: currentImage,
    machine_image: desktopImage,
    machine_config_sha256: 'e'.repeat(64),
    runtime_versions: [
      { image: currentImage, version: '1.4.0' },
      { image: previousImage, version: '1.3.9' },
      { image: desktopImage, version: '1.4.0' },
    ],
    available: true,
  };
}

describe('warm pool Retry now, watermark reconciliation, subreason, and unique action labels', () => {
  it('queues retries on stuck and pending retiring previous pools while preserving observed counters and omitting Retry now on drained history', async () => {
    const client = operatorClient();
    const user = userEvent.setup();
    const stuckBarrier: WarmPoolView = {
      ...warmPool,
      id: 'wp_stuck',
      revision: 4,
      image: previousImage,
      current_runtime: false,
      cpu_millis: 1000,
      memory_mib: 2048,
      target_replicas: 0,
      ready_replicas: null,
      observed: false,
      status: 'unavailable',
      retirement_status: 'pending',
      resource_name: 'cma-wp-stuck',
      error: 'Provider barrier prevented template removal.',
      reconciliation_failure: {
        phase: 'retirement',
        reason: 'provider_barrier',
        subreason: 'finalizer_stuck',
        observed_at_ms: observedAtMs,
        retry_after_ms: retryAfterMs,
      },
    };
    const pendingObserved: WarmPoolView = {
      ...warmPool,
      id: 'wp_pending',
      revision: 5,
      image: previousImage,
      current_runtime: false,
      cpu_millis: 2000,
      memory_mib: 4096,
      target_replicas: 0,
      provider_target_replicas: 0,
      ready_replicas: 0,
      observed: true,
      status: 'pending',
      retirement_status: 'pending',
      resource_name: 'cma-wp-pending',
      error: null,
    };
    const drained: WarmPoolView = {
      ...warmPool,
      id: 'wp_drained',
      revision: 6,
      image: previousImage,
      current_runtime: false,
      cpu_millis: 500,
      memory_mib: 1024,
      target_replicas: 0,
      provider_target_replicas: 0,
      ready_replicas: 0,
      observed: true,
      status: 'disabled',
      retirement_status: 'drained',
      resource_name: 'cma-wp-drained',
      error: null,
    };
    client.admin.listWarmPools.mockResolvedValue(
      listResponse([
        { ...warmPool, current_runtime: true, provider_target_replicas: 3 },
        stuckBarrier,
        pendingObserved,
        drained,
      ]),
    );
    client.admin.reconcileWarmPool.mockImplementation(async (id, body) => {
      if (id === stuckBarrier.id) {
        return {
          ...stuckBarrier,
          revision: body.expected_revision,
          current_runtime: undefined,
          reconciliation_failure: {
            ...stuckBarrier.reconciliation_failure!,
            retry_after_ms: queuedRetryAfterMs,
          },
        };
      }
      return {
        ...pendingObserved,
        revision: body.expected_revision,
        observed: false,
        ready_replicas: null,
        provider_target_replicas: undefined,
        current_runtime: undefined,
      };
    });

    render(<WarmPools client={client} />);
    const previousTable = await screen.findByRole('table', {
      name: 'Standard runtime previous pools',
    });

    const stuckRow = within(previousTable).getByRole('row', {
      name: 'Warm pool 1000 millicores / 2048 MiB',
    });
    const stuckNote = stuckRow.nextElementSibling as HTMLElement;
    await user.click(within(stuckNote).getByRole('button', { name: /^Pool diagnostics/ }));
    const diagnostics = within(screen.getByRole('dialog', { name: /^Pool diagnostics/ }));
    expect(diagnostics.getByText('Subreason')).toBeVisible();
    expect(diagnostics.getByText('finalizer_stuck')).toBeVisible();
    await user.keyboard('{Escape}');

    await user.click(within(stuckRow).getByRole('button', { name: /^Retry now/ }));
    expect(client.admin.reconcileWarmPool).toHaveBeenCalledWith('wp_stuck', {
      expected_revision: 4,
    });
    expect(await within(stuckNote).findByText('Retry queued.')).toHaveAttribute('role', 'status');
    expect(stuckNote.querySelector('time')).toHaveAttribute(
      'dateTime',
      new Date(queuedRetryAfterMs).toISOString(),
    );

    const pendingRow = within(previousTable).getByRole('row', {
      name: 'Warm pool 2000 millicores / 4096 MiB',
    });
    await user.click(within(pendingRow).getByRole('button', { name: /^Retry now/ }));
    expect(client.admin.reconcileWarmPool).toHaveBeenLastCalledWith('wp_pending', {
      expected_revision: 5,
    });
    const pendingNote = pendingRow.nextElementSibling as HTMLElement;
    expect(await within(pendingNote).findByText('Retry queued.')).toBeVisible();
    expect(cell(pendingRow, 'Ready')).toHaveTextContent('0');
    expect(cell(pendingRow, 'Provider target')).toHaveTextContent('0');
    expect(cell(pendingRow, 'Pending')).toHaveTextContent('0');

    await user.click(screen.getByText('Retained previous templates (1)'));
    const retainedTable = screen.getByRole('table', {
      name: 'Standard runtime retained previous templates',
    });
    const drainedRow = within(retainedTable).getByRole('row', {
      name: 'Warm pool 500 millicores / 1024 MiB',
    });
    expect(within(drainedRow).queryByRole('button', { name: /^Retry now/ })).toBeNull();
    expect(within(cell(drainedRow, 'Actions')).getByText('Drained')).toBeVisible();
  });

  it('offers Retry now on active non-drift failures and engages the review guard on 409 or network errors', async () => {
    const client = operatorClient();
    const user = userEvent.setup();
    const failingActive: WarmPoolView = {
      ...warmPool,
      id: 'wp_active_fail',
      revision: 3,
      current_runtime: true,
      status: 'unavailable',
      error: 'Provider timeout while scaling.',
      reconciliation_failure: {
        phase: 'reconciliation',
        reason: 'unavailable',
        subreason: 'webhook_timeout',
        observed_at_ms: observedAtMs,
        retry_after_ms: retryAfterMs,
      },
    };
    client.admin.listWarmPools.mockResolvedValue(listResponse([failingActive]));
    client.admin.reconcileWarmPool
      .mockRejectedValueOnce(new ApiError(409, 'Conflict', 'operator_conflict'))
      .mockRejectedValueOnce(new TypeError('Disconnected'));

    render(<WarmPools client={client} />);
    const table = await screen.findByRole('table', { name: 'Current runtime pools' });
    const row = within(table).getByRole('row', { name: /Warm pool/ });
    const note = row.nextElementSibling as HTMLElement;
    await user.click(within(note).getByRole('button', { name: /^Pool diagnostics/ }));
    const diagnostics = within(screen.getByRole('dialog', { name: /^Pool diagnostics/ }));
    expect(diagnostics.getByText('webhook_timeout')).toBeVisible();
    await user.keyboard('{Escape}');
    expect(within(note).queryByRole('button', { name: /^Reconcile watermark/ })).toBeNull();

    await user.click(within(note).getByRole('button', { name: /^Retry now/ }));
    expect(await within(note).findByText(/Read the current target before/)).toBeVisible();
    expect(within(note).getByRole('button', { name: /^Retry now/ })).toBeDisabled();

    await user.click(within(note).getByRole('button', { name: /^Read current target/ }));
    await waitFor(() =>
      expect(within(note).getByRole('button', { name: /^Retry now/ })).toBeEnabled(),
    );

    await user.click(within(note).getByRole('button', { name: /^Retry now/ }));
    expect(await within(note).findByText(/Read the current target before/)).toBeVisible();
    expect(within(note).getByRole('button', { name: /^Retry now/ })).toBeDisabled();
  });

  it('reconciles target_watermark_drift with known live count via Reconcile watermark or same-value Update target and rejects arbitrary targets', async () => {
    const client = operatorClient();
    const user = userEvent.setup();
    const drifted = driftPool({
      id: 'wp_drift_known',
      revision: 2,
      target_replicas: 3,
      provider_target_replicas: 5,
      ready_replicas: 5,
    });
    client.admin.listWarmPools.mockResolvedValue(listResponse([drifted]));
    client.admin.resizeWarmPool.mockImplementation(async (_id, body) => ({
      ...drifted,
      revision: body.expected_revision + 1,
      target_replicas: body.target_replicas,
      error: null,
      reconciliation_failure: undefined,
      status: 'pending',
    }));

    render(<WarmPools client={client} />);
    const table = await screen.findByRole('table', { name: 'Current runtime pools' });
    const row = within(table).getByRole('row', { name: /Warm pool/ });
    const note = row.nextElementSibling as HTMLElement;
    const input = within(row).getByLabelText(/^Ready Sandbox target/) as HTMLInputElement;
    const updateButton = within(row).getByRole('button', { name: /^Update target/ });

    // No Retry now during watermark drift; initial value 3 != 5 and != 0 is disallowed.
    expect(within(note).queryByRole('button', { name: /^Retry now/ })).toBeNull();
    expect(updateButton).toBeDisabled();
    expect(input).toHaveAttribute('aria-invalid', 'true');
    expect(note).toHaveTextContent('live provider target (5) or 0');

    // Disallowed non-matching target (4) keeps submit disabled and refuses programmatic submit.
    fireEvent.change(input, { target: { value: '4' } });
    expect(updateButton).toBeDisabled();
    expect(input).toHaveAttribute('aria-invalid', 'true');
    fireEvent.submit(input.closest('form')!);
    expect(client.admin.resizeWarmPool).not.toHaveBeenCalled();

    // Valid target (0) via Update target routes through the confirmation modal.
    fireEvent.change(input, { target: { value: '0' } });
    expect(updateButton).toBeEnabled();
    await user.click(updateButton);
    expect(client.admin.resizeWarmPool).not.toHaveBeenCalled();
    const modal = screen.getByRole('dialog', { name: 'Reconcile warm pool watermark' });
    expect(within(modal).getByRole('radio', { name: 'Drain to zero (0)' })).toBeChecked();
    expect(within(modal).getByRole('button', { name: 'Drain to zero (0)' })).toBeEnabled();
    await user.click(within(modal).getByRole('button', { name: 'Cancel' }));
    expect(client.admin.resizeWarmPool).not.toHaveBeenCalled();

    // Clicking Reconcile watermark lets the operator adopt live count (5).
    await user.click(within(note).getByRole('button', { name: /^Reconcile watermark/ }));
    const adoptModal = screen.getByRole('dialog', { name: 'Reconcile warm pool watermark' });
    expect(
      within(adoptModal).getByRole('radio', { name: 'Adopt live provider count (5)' }),
    ).toBeChecked();
    await user.click(
      within(adoptModal).getByRole('button', { name: 'Adopt live provider count (5)' }),
    );
    expect(client.admin.resizeWarmPool).toHaveBeenCalledExactlyOnceWith('wp_drift_known', {
      expected_revision: 2,
      target_replicas: 5,
    });
    expect(await screen.findByText('Target saved.')).toBeVisible();
    expect(screen.queryByRole('button', { name: /^Reconcile watermark/ })).toBeNull();
  });

  it('allows same-value Update target submission during target_watermark_drift through confirmation', async () => {
    const client = operatorClient();
    const user = userEvent.setup();
    const sameValueDrifted = driftPool({
      id: 'wp_drift_same',
      revision: 3,
      target_replicas: 5,
      provider_target_replicas: 5,
    });
    client.admin.listWarmPools.mockResolvedValue(listResponse([sameValueDrifted]));
    client.admin.resizeWarmPool.mockResolvedValue({
      ...sameValueDrifted,
      revision: 4,
      error: null,
      reconciliation_failure: undefined,
      status: 'pending',
    });

    render(<WarmPools client={client} />);
    const row = await screen.findByRole('row', { name: /Warm pool/ });
    const updateButton = within(row).getByRole('button', { name: /^Update target/ });
    expect(updateButton).toBeEnabled();
    await user.click(updateButton);
    expect(client.admin.resizeWarmPool).not.toHaveBeenCalled();

    const modal = screen.getByRole('dialog', { name: 'Reconcile warm pool watermark' });
    await user.click(within(modal).getByRole('button', { name: 'Adopt live provider count (5)' }));
    expect(client.admin.resizeWarmPool).toHaveBeenCalledExactlyOnceWith('wp_drift_same', {
      expected_revision: 3,
      target_replicas: 5,
    });
  });

  it('restricts unknown live provider target drift to Read current target or confirmed zero, then transitions when live count is observed', async () => {
    const client = operatorClient();
    const user = userEvent.setup();
    const unknownDrift = driftPool({
      id: 'wp_drift_unknown',
      revision: 4,
      target_replicas: 1,
      provider_target_replicas: undefined,
      ready_replicas: null,
    });
    client.admin.listWarmPools
      .mockResolvedValueOnce(listResponse([unknownDrift]))
      .mockResolvedValueOnce(
        listResponse([{ ...unknownDrift, revision: 4, provider_target_replicas: 4 }]),
      );
    client.admin.resizeWarmPool.mockResolvedValue({
      ...unknownDrift,
      revision: 5,
      target_replicas: 0,
      error: null,
      reconciliation_failure: undefined,
      status: 'pending',
    });

    render(<WarmPools client={client} />);
    const row = await screen.findByRole('row', { name: /Warm pool/ });
    const input = within(row).getByLabelText(/^Ready Sandbox target/) as HTMLInputElement;
    const updateButton = within(row).getByRole('button', { name: /^Update target/ });

    // An unknown live count permits only an explicit drain to zero.
    expect(updateButton).toBeDisabled();
    fireEvent.change(input, { target: { value: '2' } });
    expect(updateButton).toBeDisabled();
    fireEvent.change(input, { target: { value: '0' } });
    expect(updateButton).toBeEnabled();

    await user.click(updateButton);
    const modal = screen.getByRole('dialog', { name: 'Reconcile warm pool watermark' });
    expect(within(modal).queryByRole('radio')).toBeNull();
    expect(within(modal).getByRole('button', { name: 'Read current target' })).toBeEnabled();
    expect(within(modal).getByRole('button', { name: 'Confirm drain to zero (0)' })).toBeEnabled();

    // Reading current target inside Case B refreshes live count and transitions modal to Case A.
    await user.click(within(modal).getByRole('button', { name: 'Read current target' }));
    expect(
      await within(modal).findByRole('radio', { name: 'Adopt live provider count (4)' }),
    ).toBeVisible();
    // Because the operator originally submitted 0, Drain to zero (0) stays selected.
    expect(within(modal).getByRole('radio', { name: 'Drain to zero (0)' })).toBeChecked();

    await user.click(within(modal).getByRole('button', { name: 'Drain to zero (0)' }));
    expect(client.admin.resizeWarmPool).toHaveBeenCalledExactlyOnceWith('wp_drift_unknown', {
      expected_revision: 4,
      target_replicas: 0,
    });
  });

  it('gives every WarmPoolRow action button and target input a unique Label-in-Name accessible name across Standard and Shared desktop', async () => {
    const client = operatorClient();
    const items: WarmPoolView[] = [
      {
        ...warmPool,
        id: `wp_${'0'.repeat(56)}1111aaaa`,
        image: currentImage,
        cpu_millis: 1000,
        memory_mib: 4096,
        current_runtime: true,
        provider_target_replicas: 3,
      },
      {
        ...warmPool,
        id: `wp_${'0'.repeat(56)}2222bbbb`,
        image: currentImage,
        config_sha256: '1'.repeat(64),
        cpu_millis: 1000,
        memory_mib: 4096,
        current_runtime: true,
        provider_target_replicas: 5,
        status: 'unavailable',
        error: 'Drift',
        reconciliation_failure: {
          phase: 'reconciliation',
          reason: 'target_watermark_drift',
          observed_at_ms: observedAtMs,
          retry_after_ms: retryAfterMs,
        },
      },
      {
        ...warmPool,
        id: 'wp_std_prev_stuck',
        image: previousImage,
        config_sha256: '2'.repeat(64),
        cpu_millis: 1000,
        memory_mib: 4096,
        current_runtime: false,
        target_replicas: 0,
        ready_replicas: null,
        observed: false,
        status: 'unavailable',
        retirement_status: 'pending',
        error: 'Retiring blocked',
      },
      {
        ...warmPool,
        id: 'wp_desk_cur',
        machine: true,
        image: desktopImage,
        config_sha256: 'e'.repeat(64),
        cpu_millis: 2000,
        memory_mib: 8192,
        current_runtime: true,
        status: 'unavailable',
        error: 'Provider timeout',
      },
    ];
    client.admin.listWarmPools.mockResolvedValue(listResponse(items, items[1]!.id));

    render(<WarmPools client={client} />);
    await screen.findByRole('table', { name: 'Shared desktop pool' });

    const actionButtons = screen
      .getAllByRole('button')
      .filter((button) =>
        ['Update target', 'Disable pool', 'Retry now', 'Reconcile watermark'].includes(
          (button.textContent ?? '').trim(),
        ),
      );
    expect(actionButtons.length).toBeGreaterThanOrEqual(8);
    const buttonNames = actionButtons.map((button) =>
      (button.getAttribute('aria-label') ?? button.textContent ?? '').trim(),
    );
    expect(new Set(buttonNames).size).toBe(buttonNames.length);
    for (const button of actionButtons) {
      const visible = (button.textContent ?? '').trim();
      const accessible = (button.getAttribute('aria-label') ?? '').trim();
      expect(accessible.startsWith(`${visible} for `)).toBe(true);
    }
    expect(buttonNames).toContain(
      'Disable pool for Standard, cma-runtime 1.4.0, 1000 millicores / 4096 MiB, pool 1111aaaa',
    );
    expect(buttonNames).toContain(
      'Reconcile watermark for Standard, cma-runtime 1.4.0, 1000 millicores / 4096 MiB, pool 2222bbbb',
    );
    expect(buttonNames).toContain(
      'Retry now for Standard, cma-runtime 1.3.9, 1000 millicores / 4096 MiB',
    );
    expect(buttonNames).toContain(
      'Retry now for Shared desktop, cma-runtime-omarchy 1.4.0, 2000 millicores / 8192 MiB',
    );

    const targetInputs = screen.getAllByLabelText(/^Ready Sandbox target for /);
    expect(targetInputs).toHaveLength(2);
    const inputNames = targetInputs.map((input) => input.getAttribute('aria-label')!);
    expect(new Set(inputNames).size).toBe(inputNames.length);
  });
});
