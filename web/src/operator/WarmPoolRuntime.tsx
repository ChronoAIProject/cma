import type { ReactNode } from 'react';
import type { WarmPoolList, WarmPoolView } from '@cma/client';
import { Alert } from '../ui/Alert';
import { Table } from '../ui/Table';
import type { OperatorClient } from './client';
import { isDrainedHistoricalPool } from './WarmPoolDiagnostics';
import { WarmPoolImage } from './WarmPoolImage';
import { WarmPoolRow, warmPoolColumns } from './WarmPoolRow';
import { warmPoolDisambiguators } from './warmPoolLabels';

export { isDrainedHistoricalPool } from './WarmPoolDiagnostics';

export function WarmPoolRuntime({
  title,
  currentLabel,
  image,
  configSha,
  claimPoolId,
  capacityPoolId,
  showMatchingSize = false,
  available,
  pools,
  empty,
  versions,
  client,
  onChanged,
  children,
}: {
  readonly title: string;
  readonly currentLabel: string;
  readonly image: string | null | undefined;
  readonly configSha: string | null | undefined;
  readonly claimPoolId: string | null | undefined;
  readonly capacityPoolId: string | null | undefined;
  readonly showMatchingSize?: boolean;
  readonly available: boolean;
  readonly pools: readonly WarmPoolView[];
  readonly empty: string;
  readonly versions: WarmPoolList['runtime_versions'];
  readonly client: OperatorClient;
  readonly onChanged: (pool: WarmPoolView) => void;
  readonly children?: ReactNode;
}) {
  const isCurrent = (pool: WarmPoolView) =>
    pool.current_runtime ?? (pool.image === image && !pool.retirement_status);
  const current = pools.filter(isCurrent);
  const previous = pools.filter((pool) => !isCurrent(pool));
  const actionablePrevious = previous.filter((pool) => !isDrainedHistoricalPool(pool));
  const drainedPrevious = previous.filter(isDrainedHistoricalPool);
  const claimPool =
    available && claimPoolId ? current.find((pool) => pool.id === claimPoolId) : undefined;
  const capacityPool = available ? current.find((pool) => pool.id === capacityPoolId) : undefined;
  const spareDisabled = capacityPool?.target_replicas === 0;
  const ready = capacityPool?.observed ? capacityPool.ready_replicas : null;
  const previousNeedsAttention = actionablePrevious.length > 0;
  const previousLabel = `${title} previous pools`;
  const retainedLabel = `${title} retained previous templates`;
  const versionFor = (image: string) =>
    versions?.find((release) => release.image === image)?.version;
  const disambiguators = warmPoolDisambiguators(pools, versionFor);
  return (
    <section className="warm-pool-runtime warm-pool-list" aria-label={title}>
      <h3>{title}</h3>
      {image ? (
        <WarmPoolImage image={image} version={versionFor(image)} context={title} />
      ) : (
        <p className="operator-notice">No runtime image configured.</p>
      )}
      {image && spareDisabled ? (
        <p className="operator-notice">Spare capacity disabled for the default pool.</p>
      ) : null}
      {image && !spareDisabled && ready === 0 ? (
        <Alert tone="warning" title="No ready spare">
          New default-size Agents may start without a prewarmed Sandbox.
        </Alert>
      ) : null}
      {image && !spareDisabled && ready === null ? (
        <p className="operator-notice">Ready capacity unknown for new default-size Agents.</p>
      ) : null}
      {children}
      {image ? (
        <Table
          label={currentLabel}
          placement="warm-pool-table"
          columns={warmPoolColumns(false)}
          actions="Actions"
          empty={empty}
        >
          {current.map((pool) => (
            <WarmPoolRow
              key={pool.id}
              client={client}
              pool={pool}
              currentDefault={pool === claimPool}
              defaultConfiguration={Boolean(configSha && pool.config_sha256 === configSha)}
              matchingSize={
                showMatchingSize &&
                pool.current_runtime === true &&
                pool.config_sha256 !== configSha
              }
              runtimeVersion={versionFor(pool.image)}
              disambiguator={disambiguators.get(pool.id)}
              onChanged={onChanged}
            />
          ))}
        </Table>
      ) : null}
      {previousNeedsAttention ? (
        <Alert tone="warning">
          Previous runtime pools still have spare capacity or need attention. Review them below.
          Claimed Sandboxes keep running.
        </Alert>
      ) : null}
      {actionablePrevious.length > 0 ? (
        <details className="warm-pool-create" open={previousNeedsAttention}>
          <summary aria-label={`Previous runtime pools (${actionablePrevious.length}) — ${title}`}>
            Previous runtime pools ({actionablePrevious.length})
          </summary>
          <div className="warm-pool-list">
            <Table
              label={previousLabel}
              placement="warm-pool-table"
              columns={warmPoolColumns(true)}
              actions="Actions"
            >
              {actionablePrevious.map((pool) => (
                <WarmPoolRow
                  key={pool.id}
                  client={client}
                  pool={pool}
                  previousRuntime
                  runtimeVersion={versionFor(pool.image)}
                  disambiguator={disambiguators.get(pool.id)}
                  onChanged={onChanged}
                />
              ))}
            </Table>
          </div>
        </details>
      ) : null}
      {drainedPrevious.length > 0 ? (
        <details className="warm-pool-create">
          <summary
            aria-label={`Retained previous templates (${drainedPrevious.length}) — ${title}`}
          >
            Retained previous templates ({drainedPrevious.length})
          </summary>
          <div className="warm-pool-list">
            <p className="operator-notice">
              Spare capacity is at 0. These templates remain retained while older Sandboxes still
              reference them and will prune once those Sandboxes retire.
            </p>
            <Table
              label={retainedLabel}
              placement="warm-pool-table"
              columns={warmPoolColumns(true)}
              actions="Actions"
            >
              {drainedPrevious.map((pool) => (
                <WarmPoolRow
                  key={pool.id}
                  client={client}
                  pool={pool}
                  previousRuntime
                  runtimeVersion={versionFor(pool.image)}
                  disambiguator={disambiguators.get(pool.id)}
                  onChanged={onChanged}
                />
              ))}
            </Table>
          </div>
        </details>
      ) : null}
    </section>
  );
}
