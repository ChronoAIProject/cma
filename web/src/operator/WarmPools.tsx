import { useId, useState } from 'react';
import {
  ApiError,
  type WarmPoolList,
  type WarmPoolView,
  type ConfiguredWarmPool,
} from '@cma/client';
import { ActionButton } from '../ui/actions/ActionButton';
import { useAsyncAction } from '../ui/actions/useAsyncAction';
import { Alert } from '../ui/Alert';
import { AsyncStatus } from '../ui/AsyncStatus';
import { SkeletonRows } from '../ui/Skeleton';
import { IconRefreshOutline16 } from '../ui/icons';
import type { OperatorClient } from '../api/operator';
import { operatorFailure } from '../data/operator/failure';
import { useWarmPools } from '../data/operator/reads';
import { FailureNotice } from './records';
import { warmPoolsLabel } from './settingsSections';
import { WarmPoolCreate } from './WarmPoolCreate';
import { WarmPoolRuntime } from './WarmPoolRuntime';
import styles from './WarmPools.module.css';

function selectablePool(list: WarmPoolList, machine: boolean): WarmPoolView | null | undefined {
  if (!list.available) return undefined;
  const id = machine ? list.machine_selectable_pool_id : list.default_selectable_pool_id;
  if (id == null) return id;
  return list.items.find(
    (pool) =>
      pool.id === id &&
      (pool.machine === true) === machine &&
      pool.target_replicas > 0 &&
      pool.status !== 'disabled' &&
      !pool.retirement_status,
  );
}

function warmPoolRefreshSummary(list: WarmPoolList): string {
  const standard = selectablePool(list, false);
  const machine = selectablePool(list, true);
  if (standard === undefined || (list.machine_image && machine === undefined))
    return 'Warm pools updated. Active selection unavailable.';
  const active = Number(Boolean(standard)) + Number(Boolean(machine));
  return `Warm pools updated (${active} active, ${list.items.length - active} previous).`;
}

export function WarmPools({ client }: { readonly client: OperatorClient }) {
  const read = useWarmPools(client);
  const loadingId = useId();
  const [created, setCreated] = useState<
    Partial<Record<'standard' | 'machine', ConfiguredWarmPool>>
  >({});
  const error = read.error;
  const data =
    error instanceof ApiError && [401, 403, 404].includes(error.status) ? undefined : read.data;
  const failure = error === null ? undefined : operatorFailure(error);
  const initialLoading = read.isPending && read.isFetching;
  const refresh = useAsyncAction({
    availability: initialLoading ? { allowed: false, reasonId: loadingId } : { allowed: true },
    pendingLabel: 'Refreshing warm pools…',
    unknownMessage: 'Warm pools refresh failed.',
    reportUnexpectedError: () => console.warn('Unexpected warm pools refresh failure.'),
    execute: async () => {
      const result = await read.refetch({ cancelRefetch: false });
      return result.isSuccess
        ? { kind: 'succeeded', message: warmPoolRefreshSummary(result.data) }
        : { kind: 'rejected', message: 'Warm pools refresh failed.' };
    },
  });
  const refreshStatus =
    refresh.state.phase === 'settled'
      ? refresh.state.outcome.message
      : refresh.busy
        ? refresh.pendingLabel
        : '';
  const standard = data && error === null ? selectablePool(data, false) : undefined;
  const machine = data && error === null ? selectablePool(data, true) : undefined;
  const runtimes = [];
  if (data) {
    const standardImage = standard?.image || data.default_image;
    const machineImage = machine?.image || data.machine_image;
    if (standardImage)
      runtimes.push({
        value: 'standard' as const,
        label: 'Standard runtime',
        image: standardImage,
        version: data.runtime_versions?.find((release) => release.image === standardImage)?.version,
        selected: standard,
      });
    if (machineImage)
      runtimes.push({
        value: 'machine' as const,
        label: 'Shared desktop runtime',
        image: machineImage,
        version: data.runtime_versions?.find((release) => release.image === machineImage)?.version,
        selected: machine,
      });
  }
  const changed = (pool: WarmPoolView) => void read.accept(pool);
  return (
    <section className={styles.pools} aria-label={warmPoolsLabel}>
      <header className={styles.header}>
        <h2>{warmPoolsLabel}</h2>
        <ActionButton variant="outline" size="sm" action={refresh} icon={<IconRefreshOutline16 />}>
          Refresh pools
        </ActionButton>
        {initialLoading && (
          <span id={loadingId} hidden>
            Loading warm pools
          </span>
        )}
      </header>
      <AsyncStatus as="p" className="sr-only" live="polite" aria-atomic="true">
        {refreshStatus}
      </AsyncStatus>
      <FailureNotice failure={failure} />
      {/* A refresh keeps the tables in place; only a first read reserves their rows. */}
      {(initialLoading || refresh.busy) && data === undefined ? (
        <SkeletonRows label="Loading warm pools" />
      ) : null}
      {data ? (
        <>
          {!data.available ? (
            <Alert tone="info">
              Warm pool capacity is currently unavailable. Refresh to check the runtime selections.
            </Alert>
          ) : null}
          <p className="operator-notice">
            Set a target to 0 to disable spare capacity. Agents that have already claimed a Sandbox
            keep running.
          </p>
          <WarmPoolCreate
            client={client}
            runtimes={runtimes}
            cpuMillis={data.default_cpu_millis}
            memoryMib={data.default_memory_mib}
            onResult={(runtime, receipt) => {
              setCreated((previous) => ({ ...previous, [runtime]: receipt }));
              void read.refreshSelection(runtime);
            }}
          />
          <WarmPoolRuntime
            title="Standard runtime"
            currentLabel="Current runtime pools"
            image={data.default_image}
            selected={standard}
            created={created.standard}
            pools={data.items.filter((pool) => pool.machine !== true)}
            versions={data.runtime_versions}
            client={client}
            onChanged={changed}
          />
          <WarmPoolRuntime
            title="Shared desktop runtime"
            currentLabel="Shared desktop pool"
            image={data.machine_image}
            selected={machine}
            created={created.machine}
            pools={data.items.filter((pool) => pool.machine === true)}
            versions={data.runtime_versions}
            client={client}
            onChanged={changed}
          />
        </>
      ) : null}
    </section>
  );
}
