import type { EffectiveConfigRow, EffectiveConfigSnapshot } from '@cma/client';
import { Table } from '../ui/Table';
import { Timestamp } from './records';
import styles from './EffectiveConfig.module.css';

const columns = [{ header: 'Setting' }, { header: 'Startup value' }, { header: 'Source' }] as const;

const origins = {
  default: 'Default',
  env: 'Environment',
  feature_bundle: 'Feature bundle',
  standalone_override: 'Standalone override',
};

const inactive = {
  not_applicable: 'Not applicable',
  ignored_compat: 'Ignored for compatibility',
  deferred: 'Deferred',
};

function valueLabel(row: EffectiveConfigRow) {
  if (row.redacted) return '[REDACTED]';
  if (row.state !== 'effective') return inactive[row.state];
  if (row.value === null) return 'Unset';
  if (row.kind === 'bundle') return 'Expanded into settings';
  if (Array.isArray(row.value)) return row.value.length === 0 ? 'Empty list' : row.value.join(', ');
  const kind = row.kind.replace(/^optional_/, '');
  if (kind === 'duration_ns') return `${String(row.value)} ns`;
  if (kind === 'f32' || kind === 'f64') {
    const bytes = Uint8Array.from(String(row.value).match(/../g) ?? [], (part) =>
      parseInt(part, 16),
    );
    const view = new DataView(bytes.buffer);
    const number = kind === 'f32' ? view.getFloat32(0) : view.getFloat64(0);
    return Object.is(number, -0) ? '−0' : String(number);
  }
  return String(row.value);
}

function sourceLabel(row: EffectiveConfigRow) {
  if (row.source === null) return '—';
  if (row.via === 'derived') return 'Derived';
  if (row.via === 'secret_file') return 'Secret file';
  return origins[row.source];
}

export function EffectiveConfigSnapshotView({
  snapshot,
  serviceLabel,
}: {
  readonly snapshot: EffectiveConfigSnapshot;
  readonly serviceLabel: string;
}) {
  return (
    <>
      <p className="operator-notice">
        Captured <Timestamp value={snapshot.captured_at} /> (SGT)
      </p>
      {!snapshot.hash_complete ? (
        <p className="operator-notice">Snapshot coverage is incomplete.</p>
      ) : null}
      {snapshot.settings.length > 0 ? (
        <ConfigTable label={`${serviceLabel} settings`} rows={snapshot.settings} />
      ) : null}
      {snapshot.effects.length > 0 ? (
        <>
          <h3>Derived effects</h3>
          <ConfigTable label={`${serviceLabel} derived effects`} rows={snapshot.effects} />
        </>
      ) : null}
    </>
  );
}

function ConfigTable({
  label,
  rows,
}: {
  readonly label: string;
  readonly rows: readonly EffectiveConfigRow[];
}) {
  return (
    <Table
      label={label}
      columns={columns}
      placement={styles.tablePlacement}
      empty="No settings were reported."
    >
      {rows.map((row) => (
        <tr key={row.name} role="row">
          <th scope="row" role="rowheader">
            <span>{row.name}</span>
          </th>
          <td role="cell">
            <span className={styles.fieldLabel} aria-hidden="true">
              {columns[1].header}
            </span>
            <span>{valueLabel(row)}</span>
          </td>
          <td role="cell">
            <span className={styles.fieldLabel} aria-hidden="true">
              {columns[2].header}
            </span>
            <span>{sourceLabel(row)}</span>
          </td>
        </tr>
      ))}
    </Table>
  );
}
