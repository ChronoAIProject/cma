import type { WarmPoolList, WarmPoolView, ConfiguredWarmPool } from '@cma/client';
import { Alert } from '../ui/Alert';
import { Table } from '../ui/Table';
import type { OperatorClient } from '../api/operator';
import { isDrainedHistoricalPool } from './WarmPoolDiagnostics';
import { WarmPoolImage } from './WarmPoolImage';
import { WarmPoolRow, warmPoolColumns } from './WarmPoolRow';
import { warmPoolDisambiguators, warmPoolSizeLabel } from './warmPoolLabels';
import styles from './WarmPools.module.css';

export { isDrainedHistoricalPool } from './WarmPoolDiagnostics';

export function WarmPoolRuntime({
  title,
  currentLabel,
  image,
  selected,
  created,
  pools,
  versions,
  client,
  onChanged,
}: {
  readonly title: string;
  readonly currentLabel: string;
  readonly image: string | null | undefined;
  readonly created?: ConfiguredWarmPool;
  readonly selected: WarmPoolView | null | undefined;
  readonly pools: readonly WarmPoolView[];
  readonly versions: WarmPoolList['runtime_versions'];
  readonly client: OperatorClient;
  readonly onChanged: (pool: WarmPoolView) => void;
}) {
  const displayedImage = selected?.image ?? image;
  const previous = pools.filter((pool) => pool !== selected);
  const actionablePrevious = previous.filter((pool) => !isDrainedHistoricalPool(pool));
  const drainedPrevious = previous.filter(isDrainedHistoricalPool);
  const disabled = created?.disabled_pool;
  const replacementNote = disabled
    ? `Disabled ${disabled.id} at replacement (${warmPoolSizeLabel(disabled)}, target ${disabled.target_replicas}, Ready ${disabled.ready_replicas ?? 'unknown'}).`
    : undefined;
  const ready = selected?.observed ? selected.ready_replicas : null;
  const previousNeedsAttention = selected !== undefined && actionablePrevious.length > 0;
  const historyLabel = selected === undefined ? 'Recorded pools' : 'Pool history';
  const previousLabel = `${title} previous pools`;
  const retainedLabel = `${title} retained previous templates`;
  const versionFor = (image: string) =>
    versions?.find((release) => release.image === image)?.version;
  const disambiguators = warmPoolDisambiguators(pools, versionFor);
  return (
    <section className={styles.runtime} aria-label={title}>
      <header className={styles.header}>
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
      </header>
      {selected ? (
        <p className="operator-notice">New Agents use {warmPoolSizeLabel(selected)}.</p>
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
          placement={styles.tablePlacement}
          columns={warmPoolColumns(false)}
          actions="Actions"
          empty={selected === null ? 'No active pool.' : 'Active pool unknown.'}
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
      {created && <p role="status">Pool target saved for {created.id}.</p>}
      {replacementNote && !previous.some((pool) => pool.id === disabled?.id) && (
        <p className="operator-notice">{replacementNote}</p>
      )}
      {previousNeedsAttention ? (
        <Alert tone="warning">
          Other pools have spare capacity or need attention. Review them below. Claimed Sandboxes
          keep running.
        </Alert>
      ) : null}
      {actionablePrevious.length > 0 ? (
        <details className={styles.disclosure} open>
          <summary aria-label={`${historyLabel} (${actionablePrevious.length}) — ${title}`}>
            {historyLabel} ({actionablePrevious.length})
          </summary>
          <div className={styles.list}>
            <Table
              label={previousLabel}
              placement={styles.tablePlacement}
              columns={warmPoolColumns(true)}
              actions="Actions"
            >
              {actionablePrevious.map((pool) => (
                <WarmPoolRow
                  key={pool.id}
                  client={client}
                  pool={pool}
                  previousRuntime
                  replacementNote={pool.id === disabled?.id ? replacementNote : undefined}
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
        <details
          className={styles.disclosure}
          open={drainedPrevious.some((pool) => pool.id === disabled?.id)}
        >
          <summary
            aria-label={`Retained previous templates (${drainedPrevious.length}) — ${title}`}
          >
            Retained previous templates ({drainedPrevious.length})
          </summary>
          <div className={styles.list}>
            <p className="operator-notice">
              Spare capacity is at 0. These templates remain retained while older Sandboxes still
              reference them and will prune once those Sandboxes retire.
            </p>
            <Table
              label={retainedLabel}
              placement={styles.tablePlacement}
              columns={warmPoolColumns(true)}
              actions="Actions"
            >
              {drainedPrevious.map((pool) => (
                <WarmPoolRow
                  key={pool.id}
                  client={client}
                  pool={pool}
                  previousRuntime
                  replacementNote={pool.id === disabled?.id ? replacementNote : undefined}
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
