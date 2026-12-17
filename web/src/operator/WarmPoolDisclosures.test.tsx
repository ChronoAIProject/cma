import { screen, within } from '@testing-library/react';
import { renderWithQueryClient as render } from '../test/query';
import userEvent from '@testing-library/user-event';
import type { WarmPoolView } from '@cma/client';
import { describe, expect, it } from 'vitest';
import { WarmPools } from './WarmPools';
import { warmPoolDisambiguators } from './warmPoolLabels';
import { operatorClient, warmPool } from './testFixtures';

const currentStandardImage = `registry.example/cma-runtime@sha256:${'a'.repeat(64)}`;
const previousStandardImage = `registry.example/cma-runtime@sha256:${'b'.repeat(64)}`;
const untaggedStandardImage = `registry.example/cma-runtime@sha256:${'c'.repeat(64)}`;
const currentDesktopImage = `registry.example/cma-runtime-omarchy@sha256:${'d'.repeat(64)}`;
const previousDesktopImage = `registry.example/cma-runtime-omarchy@sha256:${'e'.repeat(64)}`;

const observedAtMs = Date.UTC(2026, 8, 6, 1, 15, 0);
const retryAfterMs = Date.UTC(2026, 8, 6, 1, 20, 0);

function accessibleSummaryName(summary: HTMLElement): string {
  return (summary.getAttribute('aria-label') ?? summary.textContent ?? '').trim();
}

describe('warm pool disclosure accessible names', () => {
  it('gives every Pool configuration, Pool diagnostics, image, and history disclosure a unique Label-in-Name accessible name', async () => {
    const client = operatorClient();
    const user = userEvent.setup();
    const items: WarmPoolView[] = [
      {
        ...warmPool,
        id: `wp_${'0'.repeat(56)}1111aaaa`,
        image: currentStandardImage,
        cpu_millis: 1000,
        memory_mib: 4096,
        current_runtime: true,
        provider_target_replicas: 3,
      },
      {
        ...warmPool,
        id: 'wp_std_cur_2000',
        image: currentStandardImage,
        config_sha256: '1'.repeat(64),
        cpu_millis: 2000,
        memory_mib: 8192,
        current_runtime: true,
        provider_target_replicas: 3,
      },
      {
        ...warmPool,
        id: `wp_${'0'.repeat(56)}2222bbbb`,
        image: currentStandardImage,
        config_sha256: '2'.repeat(64),
        cpu_millis: 1000,
        memory_mib: 4096,
        current_runtime: false,
        target_replicas: 1,
        ready_replicas: 1,
        provider_target_replicas: 1,
      },
      {
        ...warmPool,
        id: 'wp_std_prev_barrier',
        image: previousStandardImage,
        config_sha256: '3'.repeat(64),
        cpu_millis: 2000,
        memory_mib: 8192,
        current_runtime: false,
        target_replicas: 0,
        ready_replicas: null,
        observed: false,
        status: 'unavailable',
        retirement_status: 'pending',
        resource_name: 'cma-wp-std-prev-barrier',
        error: null,
        reconciliation_failure: {
          phase: 'retirement',
          reason: 'provider_barrier',
          observed_at_ms: observedAtMs,
          retry_after_ms: retryAfterMs,
        },
      },
      {
        ...warmPool,
        id: 'wp_std_prev_unversioned',
        image: untaggedStandardImage,
        config_sha256: '4'.repeat(64),
        cpu_millis: 500,
        memory_mib: 1024,
        current_runtime: false,
        target_replicas: 0,
        ready_replicas: 0,
        provider_target_replicas: 0,
        status: 'disabled',
        retirement_status: 'drained',
        resource_name: 'cma-wp-std-prev-unversioned',
      },
      {
        ...warmPool,
        id: 'wp_desk_cur_2000',
        machine: true,
        image: currentDesktopImage,
        config_sha256: '5'.repeat(64),
        cpu_millis: 2000,
        memory_mib: 8192,
        current_runtime: true,
        provider_target_replicas: 3,
      },
      {
        ...warmPool,
        id: 'wp_desk_prev_2000',
        machine: true,
        image: previousDesktopImage,
        config_sha256: '6'.repeat(64),
        cpu_millis: 2000,
        memory_mib: 8192,
        current_runtime: false,
        target_replicas: 1,
        ready_replicas: 1,
        provider_target_replicas: 1,
      },
      {
        ...warmPool,
        id: 'wp_desk_drained_1000',
        machine: true,
        image: previousDesktopImage,
        config_sha256: '7'.repeat(64),
        cpu_millis: 1000,
        memory_mib: 4096,
        current_runtime: false,
        target_replicas: 0,
        ready_replicas: 0,
        provider_target_replicas: 0,
        status: 'disabled',
        retirement_status: 'drained',
        resource_name: 'cma-wp-desk-drained',
      },
    ];
    client.admin.listWarmPools.mockResolvedValue({
      items,
      default_cpu_millis: 1000,
      default_memory_mib: 4096,
      default_config_sha256: warmPool.config_sha256,
      default_image: currentStandardImage,
      default_selectable_pool_id: items[0]!.id,
      machine_selectable_pool_id: 'wp_desk_cur_2000',
      default_claim_pool_id: `wp_${'0'.repeat(56)}1111aaaa`,
      default_capacity_pool_id: `wp_${'0'.repeat(56)}1111aaaa`,
      machine_image: currentDesktopImage,
      machine_config_sha256: '5'.repeat(64),
      machine_claim_pool_id: 'wp_desk_cur_2000',
      machine_capacity_pool_id: 'wp_desk_cur_2000',
      runtime_versions: [
        { image: currentStandardImage, version: '0.19.71' },
        { image: previousStandardImage, version: '0.19.70' },
        { image: currentDesktopImage, version: '0.19.71' },
        { image: previousDesktopImage, version: '0.19.70' },
      ],
      available: true,
    });

    const { container } = render(<WarmPools client={client} />);
    await screen.findByRole('table', { name: 'Current runtime pools' });

    const standardSection = screen.getByRole('region', { name: 'Standard runtime' });
    const desktopSection = screen.getByRole('region', { name: 'Shared desktop runtime' });
    await user.click(within(standardSection).getByText('Retained previous templates (1)'));
    await user.click(within(desktopSection).getByText('Retained previous templates (1)'));

    const summaries = Array.from(
      container.querySelectorAll<HTMLElement>('summary, button[aria-haspopup="dialog"]'),
    );
    expect(summaries.length).toBeGreaterThan(16);

    const names = summaries.map(accessibleSummaryName);
    expect(new Set(names).size).toBe(names.length);

    for (const summary of summaries) {
      const visible = (summary.textContent ?? '').trim();
      const accessible = accessibleSummaryName(summary);
      expect(accessible.toLowerCase().startsWith(visible.toLowerCase())).toBe(true);
    }

    const configSummaries = summaries.filter(
      (summary) => (summary.textContent ?? '').trim() === 'Pool configuration',
    );
    const diagnosticSummaries = summaries.filter(
      (summary) => (summary.textContent ?? '').trim() === 'Pool diagnostics',
    );
    expect(configSummaries).toHaveLength(items.length);
    expect(diagnosticSummaries).toHaveLength(items.length);

    const configNames = configSummaries.map(accessibleSummaryName);
    const diagnosticNames = diagnosticSummaries.map(accessibleSummaryName);

    // Colliding current + superseded Standard rows receive short pool ID disambiguators.
    expect(configNames).toContain(
      'Pool configuration — Standard, cma-runtime 0.19.71, 1000 millicores / 4096 MiB, pool 1111aaaa',
    );
    expect(configNames).toContain(
      'Pool configuration — Standard, cma-runtime 0.19.71, 1000 millicores / 4096 MiB, pool 2222bbbb',
    );

    // Non-colliding rows stay concise while including family, runtime version, and size.
    expect(configNames).toContain(
      'Pool configuration — Standard, cma-runtime 0.19.71, 2000 millicores / 8192 MiB',
    );
    expect(configNames).toContain(
      'Pool configuration — Shared desktop, cma-runtime-omarchy 0.19.71, 2000 millicores / 8192 MiB',
    );
    expect(configNames).toContain(
      'Pool configuration — Standard, cma-runtime sha256:cccccccccccc, 500 millicores / 1024 MiB',
    );

    // Note-row failure diagnostics also carry the full pool identity.
    expect(diagnosticNames).toContain(
      'Pool diagnostics — Standard, cma-runtime 0.19.70, 2000 millicores / 8192 MiB',
    );
    expect(diagnosticNames).toContain(
      'Pool diagnostics — Shared desktop, cma-runtime-omarchy 0.19.70, 1000 millicores / 4096 MiB',
    );

    // History section disclosures disambiguate Standard vs Shared desktop.
    expect(names).toContain('Pool history (3) — Standard runtime');
    expect(names).toContain('Pool history (1) — Shared desktop runtime');
    expect(names).toContain('Retained previous templates (1) — Standard runtime');
    expect(names).toContain('Retained previous templates (1) — Shared desktop runtime');
  });

  it('disambiguates colliding pools even when long pool IDs share identical trailing characters', () => {
    const first = { ...warmPool, id: `wp_aaaa1111${'0'.repeat(48)}ffffffff` };
    const second = { ...warmPool, id: `wp_bbbb2222${'0'.repeat(48)}ffffffff` };
    const result = warmPoolDisambiguators([first, second], () => '0.19.71');
    expect(result.get(first.id)).toBe('aaaa1111');
    expect(result.get(second.id)).toBe('bbbb2222');
  });
});
