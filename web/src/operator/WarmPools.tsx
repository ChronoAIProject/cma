import { useLayoutEffect, useRef, useState } from 'react';
import { ApiError, type WarmPoolList, type WarmPoolView } from '@cma/client';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { focusLostToDocument } from '../ui/focus';
import { SkeletonRows } from '../ui/Skeleton';
import { IconRefreshOutline16 } from '../ui/icons';
import type { OperatorClient } from './client';
import { operatorFailure } from './failure';
import { useWarmPools } from '../data/operator';
import { FailureNotice } from './records';
import { WarmPoolCreate } from './WarmPoolCreate';
import { WarmPoolRuntime } from './WarmPoolRuntime';
import './WarmPools.css';

function isCurrentRuntimePool(list: WarmPoolList, pool: WarmPoolView): boolean {
  const image = pool.machine === true ? list.machine_image : list.default_image;
  return pool.current_runtime ?? (pool.image === image && !pool.retirement_status);
}

function warmPoolRefreshSummary(list: WarmPoolList): string {
  const active = list.items.filter((pool) => isCurrentRuntimePool(list, pool)).length;
  const previous = list.items.length - active;
  return list.available
    ? `Warm pools updated (${active} active, ${previous} previous).`
    : `Warm pools updated (${active} active, ${previous} previous; capacity unavailable).`;
}

export function WarmPools({ client }: { readonly client: OperatorClient }) {
  const read = useWarmPools(client);
  const [refreshStatus, setRefreshStatus] = useState('');
  const [refreshing, setRefreshing] = useState(false);
  const refreshButtonRef = useRef<HTMLButtonElement>(null);
  const restoreFocus = useRef(false);
  const error = read.error;
  const data =
    error instanceof ApiError && [401, 403, 404].includes(error.status) ? undefined : read.data;
  const failure = error === null ? undefined : operatorFailure(error);
  const busy = refreshing || (read.isPending && read.isFetching);
  useLayoutEffect(() => {
    if (busy || !restoreFocus.current) return;
    restoreFocus.current = false;
    if (focusLostToDocument()) {
      refreshButtonRef.current?.focus({ preventScroll: true });
    }
  }, [busy]);
  const changed = (pool: WarmPoolView) => void read.accept(pool);
  return (
    <section className="warm-pools" aria-label="Warm pools">
      <header className="warm-pool-header">
        <div>
          <h2>Warm pools</h2>
          <p className="operator-notice">
            Prewarm runtime images with a fixed CPU and memory allocation to shorten Agent startup.
          </p>
        </div>
        <Button
          ref={refreshButtonRef}
          disabled={busy}
          icon={<IconRefreshOutline16 />}
          onClick={() => {
            if (document.activeElement === refreshButtonRef.current) {
              restoreFocus.current = true;
            }
            setRefreshStatus('Refreshing warm pools…');
            setRefreshing(true);
            void read.refetch({ cancelRefetch: false }).then((result) => {
              setRefreshing(false);
              setRefreshStatus(
                result.isSuccess
                  ? warmPoolRefreshSummary(result.data)
                  : 'Warm pools refresh failed.',
              );
            });
          }}
        >
          Refresh pools
        </Button>
      </header>
      <p className="sr-only" role="status" aria-live="polite" aria-atomic="true">
        {refreshStatus}
      </p>
      <FailureNotice failure={failure} />
      {/* A refresh keeps the tables in place; only a first read reserves their rows. */}
      {busy && data === undefined ? <SkeletonRows label="Loading warm pools" /> : null}
      {data ? (
        <>
          {!data.available ? (
            <Alert tone="info">
              Warm pool capacity is currently unavailable. Saved targets will be applied when the
              runtime service is ready.
            </Alert>
          ) : null}
          <p className="operator-notice">
            Set a target to 0 to disable spare capacity. Agents that have already claimed a Sandbox
            keep running.
          </p>
          <WarmPoolRuntime
            title="Standard runtime"
            currentLabel="Current runtime pools"
            image={data.default_image}
            configSha={data.default_config_sha256}
            claimPoolId={data.default_claim_pool_id}
            capacityPoolId={data.default_capacity_pool_id}
            showMatchingSize
            available={data.available}
            pools={data.items.filter((pool) => pool.machine !== true)}
            empty="No warm pools configured for the current runtime."
            versions={data.runtime_versions}
            client={client}
            onChanged={changed}
          >
            <WarmPoolCreate
              client={client}
              image={data.default_image}
              cpuMillis={data.default_cpu_millis}
              memoryMib={data.default_memory_mib}
              onChanged={changed}
            />
          </WarmPoolRuntime>
          <WarmPoolRuntime
            title="Shared desktop runtime"
            currentLabel="Shared desktop pool"
            image={data.machine_image}
            configSha={data.machine_config_sha256}
            claimPoolId={data.machine_claim_pool_id}
            capacityPoolId={data.machine_capacity_pool_id}
            available={data.available}
            pools={data.items.filter((pool) => pool.machine === true)}
            empty="No shared desktop pool is recorded for this image yet."
            versions={data.runtime_versions}
            client={client}
            onChanged={changed}
          />
        </>
      ) : null}
    </section>
  );
}
