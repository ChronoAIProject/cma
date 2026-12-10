import type { WarmPoolList, WarmPoolView } from '@cma/client';
import { Alert } from '../ui/Alert';
import { Table } from '../ui/Table';
import type { OperatorClient } from './client';
import { isDrainedHistoricalPool } from './WarmPoolDiagnostics';
import { WarmPoolImage } from './WarmPoolImage';
import { WarmPoolRow, warmPoolColumns } from './WarmPoolRow';
import { warmPoolDisambiguators, warmPoolSizeLabel } from './warmPoolLabels';

export { isDrainedHistoricalPool } from './WarmPoolDiagnostics';

export function WarmPoolRuntime({
  title,
  currentLabel,
  image,
  selectableId,
  available,
  pools,
  empty,
  versions,
  client,
  onChanged,
}: {
  readonly title: string;
  readonly currentLabel: string;
  readonly image: string | null | undefined;
  readonly selectableId: string | null | undefined;
  readonly available: boolean;
  readonly pools: readonly WarmPoolView[];
  readonly empty: string;
  readonly versions: WarmPoolList['runtime_versions'];
  readonly client: OperatorClient;
  readonly onChanged: (pool: WarmPoolView) => void;
}) {
  const selected = pools.find(
    (pool) =>
      pool.id === selectableId &&
      pool.target_replicas > 0 &&
      !pool.retirement_status &&
      pool.status !== 'disabled',
  );
  const displayedImage = selected?.image ?? image;
  const previous = pools.filter((pool) => pool !== selected);
  const actionablePrevious = previous.filter((pool) => !isDrainedHistoricalPool(pool));
  const drainedPrevious = previous.filter(isDrainedHistoricalPool);
  const ready = available && selected?.observed ? selected.ready_replicas : null;
  const previousNeedsAttention = actionablePrevious.length > 0;
  const previousLabel = `${title} previous pools`;
  const retainedLabel = `${title} retained previous templates`;
  const versionFor = (image: string) =>
    versions?.find((release) => release.image === image)?.version;
  const disambiguators = warmPoolDisambiguators(pools, versionFor);
  return (
    <section className="warm-pool-runtime warm-pool-list" aria-label={title}>
      <h3>{title}</h3>
      {displayedImage ? (
        <WarmPoolImage
          image={displayedImage}
          version={versionFor(displayedImage)}
          context={title}
        />
      ) : (
        <p className="operator-notice">No runtime image configured.</p>
      )}
      {selected ? (
        <p className="operator-notice">New Agents use {warmPoolSizeLabel(selected)}.</p>
      ) : image && available && selectableId === null ? (
        <p className="operator-notice">No active pool.</p>
      ) : image ? (
        <p className="operator-notice">Active pool unknown.</p>
      ) : null}
      {selected && ready === 0 ? (
        <Alert tone="warning" title="No ready spare">
          New default-size Agents may start without a prewarmed Sandbox.
        </Alert>
      ) : null}
      {selected && ready === null ? (
        <p className="operator-notice">Ready capacity unknown for new default-size Agents.</p>
      ) : null}
      {displayedImage ? (
        <Table
          label={currentLabel}
          placement="warm-pool-table"
          columns={warmPoolColumns(false)}
          actions="Actions"
          empty={empty}
        >
          {selected && (
            <WarmPoolRow
              key={selected.id}
              client={client}
              pool={selected}
              currentDefault
              runtimeVersion={versionFor(selected.image)}
              disambiguator={disambiguators.get(selected.id)}
              onChanged={onChanged}
            />
          )}
        </Table>
      ) : null}
      {previousNeedsAttention ? (
        <Alert tone="warning">
          Other pools have spare capacity or need attention. Review them below. Claimed Sandboxes
          keep running.
        </Alert>
      ) : null}
      {actionablePrevious.length > 0 ? (
        <details className="warm-pool-create" open={previousNeedsAttention}>
          <summary aria-label={`Pool history (${actionablePrevious.length}) — ${title}`}>
            Pool history ({actionablePrevious.length})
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
