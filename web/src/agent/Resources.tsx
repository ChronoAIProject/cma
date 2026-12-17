import type { ReactElement } from 'react';
import { Card } from '../ui/Card';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Skeleton } from '../ui/Skeleton';
import { useCmaClient } from '../api/context';
import { useAgentResourceReadings, useAgentSandboxCapacity } from '../data/agentDetails/resources';
import type { SandboxResourceAvailability } from './sandboxInput';
import styles from './Resources.module.css';

export { cpuMillis } from '../data/agentDetails/resources';

const notReported = 'Not reported';

export function formatBytes(value: number): string {
  const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB'];
  const unit =
    value < 1024 ? 0 : Math.min(Math.floor(Math.log(value) / Math.log(1024)), units.length - 1);
  return `${new Intl.NumberFormat('en', { maximumFractionDigits: 1 }).format(value / 1024 ** unit)} ${units[unit]}`;
}

function BoundedReading({
  label,
  value,
  limit,
  configured = false,
  format,
  missing,
}: {
  readonly label: string;
  readonly value?: number | null;
  readonly limit?: number | null;
  readonly configured?: boolean;
  readonly format: (value: number) => string;
  readonly missing: string | ReactElement;
}) {
  const percent =
    value === undefined || value === null || limit === undefined || limit === null || limit <= 0
      ? undefined
      : Math.min(100, Math.max(0, (value / limit) * 100));
  return (
    <div className={styles.reading}>
      <dt className={styles.label}>{label}</dt>
      <dd
        className={styles.value}
        data-unreported={value == null && missing === notReported ? '' : undefined}
      >
        {value === undefined || value === null ? (
          missing
        ) : (
          <>
            {format(value)}
            {limit != null ? ` / ${format(limit)}${configured ? ' configured' : ''}` : ''}
          </>
        )}
        {percent === undefined ? null : (
          <span
            className={styles.meter}
            role="progressbar"
            aria-label={label}
            aria-valuemin={0}
            aria-valuemax={limit ?? 0}
            aria-valuenow={Math.min(limit ?? 0, value ?? 0)}
            aria-valuetext={`${format(value ?? 0)} of ${format(limit ?? 0)}${configured ? ' configured' : ''}`}
          >
            <span className={styles.meterFill} style={{ width: `${String(percent)}%` }} />
          </span>
        )}
      </dd>
    </div>
  );
}

const cpuPrecision = { maximumFractionDigits: 2 };
const cpuNumber = new Intl.NumberFormat('en', cpuPrecision);
const cpuPlural = new Intl.PluralRules('en', cpuPrecision);

function formatCores(millicores: number): string {
  const cores = millicores / 1000;
  return `${cpuNumber.format(cores)} ${cpuPlural.select(cores) === 'one' ? 'core' : 'cores'}`;
}

function formatUptime(milliseconds: number) {
  const minutes = Math.floor(milliseconds / 60_000);
  if (minutes < 1) return 'Under a minute';
  const hours = Math.floor(minutes / 60);
  return hours ? `${hours}h ${minutes % 60}m` : `${minutes}m`;
}

export function Resources({
  agentId,
  sandboxId,
  availability,
  release = notReported,
}: {
  readonly agentId?: string;
  readonly sandboxId: string;
  readonly availability: SandboxResourceAvailability;
  readonly release?: string;
}) {
  const client = useCmaClient();
  const runtimeVersion = availability.state === 'live' ? availability.runtimeVersion : undefined;
  const current = useAgentResourceReadings(client, agentId, sandboxId, runtimeVersion);
  const reading = current?.reading;
  const paused = availability.state === 'paused';
  const inactive = availability.state !== 'live';
  const pending =
    availability.state === 'checking' ||
    (!inactive && reading === undefined && current?.error === undefined);
  const missingReading = pending ? (
    <Skeleton width="min(140px, 75%)" height={14} />
  ) : paused ? (
    'Paused'
  ) : (
    notReported
  );
  const runtimeReading = pending || paused ? missingReading : release;
  const notice = inactive ? availability.notice : current?.error;
  const memoryObserved = (reading?.memory_bytes_limit ?? 0) > 0;
  const cpuObserved = (reading?.cpu_millis_limit ?? 0) > 0;
  const needsAllocation = reading !== undefined && (!memoryObserved || !cpuObserved);
  const capacity = useAgentSandboxCapacity(
    client,
    sandboxId,
    agentId,
    runtimeVersion,
    needsAllocation,
  );
  return (
    <section className={styles.instruments} aria-label="Sandbox resources">
      <Card layout="list">
        <dl className={styles.machine} aria-label="Resources" aria-busy={pending}>
          <div className={styles.reading}>
            <dt className={styles.label}>Uptime</dt>
            <dd
              className={styles.value}
              data-unreported={
                reading === undefined && missingReading === notReported ? '' : undefined
              }
            >
              {inactive || reading === undefined ? missingReading : formatUptime(reading.uptime_ms)}
            </dd>
          </div>
          <BoundedReading
            label="CPU"
            value={current?.cpu}
            limit={cpuObserved ? reading?.cpu_millis_limit : capacity?.cpuMillis}
            configured={!cpuObserved && capacity !== undefined}
            format={formatCores}
            missing={
              !inactive && reading !== undefined && reading.cpu_usage_usec !== null
                ? 'measuring'
                : missingReading
            }
          />
          <BoundedReading
            label="Memory"
            value={reading?.memory_bytes_used}
            limit={memoryObserved ? reading?.memory_bytes_limit : capacity?.memoryBytes}
            configured={!memoryObserved && capacity !== undefined}
            format={formatBytes}
            missing={missingReading}
          />
          <div className={styles.reading}>
            <dt className={styles.label}>Runtime</dt>
            <dd
              className={styles.value}
              data-unreported={runtimeReading === notReported ? '' : undefined}
            >
              {runtimeReading}
            </dd>
          </div>
        </dl>
      </Card>
      <AsyncStatus
        as="p"
        className={styles.machineNotice}
        live="polite"
        aria-label={pending ? (notice ?? 'Loading resource readings') : undefined}
      >
        {pending ? undefined : notice}
      </AsyncStatus>
    </section>
  );
}
