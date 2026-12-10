import type { ReactNode } from 'react';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Presence } from '../ui/Presence';
import { useCmaClient } from '../api/context';
import { useAgentResourceReadings, useAgentSandboxCapacity } from '../data/agentDetails/resources';
import type { SandboxResourceAvailability } from './sandboxInput';
import './Resources.css';

export { cpuMillis } from '../data/agentDetails/resources';

export function formatBytes(value: number): string {
  const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB'];
  const unit =
    value < 1024 ? 0 : Math.min(Math.floor(Math.log(value) / Math.log(1024)), units.length - 1);
  return `${new Intl.NumberFormat('en', { maximumFractionDigits: 1 }).format(value / 1024 ** unit)} ${units[unit]}`;
}

export function BoundedReading({
  label,
  value,
  limit,
  configured = false,
  format,
  missing = 'not reported',
}: {
  readonly label: string;
  readonly value?: number | null;
  readonly limit?: number | null;
  readonly configured?: boolean;
  readonly format: (value: number) => string;
  readonly missing?: string;
}) {
  const percent =
    value === undefined || value === null || limit === undefined || limit === null || limit <= 0
      ? undefined
      : Math.min(100, Math.max(0, (value / limit) * 100));
  return (
    <div className="resources__row">
      <span className="resources__figure">
        {label} ·{' '}
        {value === undefined || value === null ? (
          missing
        ) : (
          <>
            {format(value)}
            {limit === undefined || limit === null
              ? ''
              : ` / ${format(limit)}${configured ? ' configured' : ''}`}
          </>
        )}
      </span>
      {percent === undefined ? null : (
        <span
          className="resources__track"
          role="progressbar"
          aria-label={label}
          aria-valuemin={0}
          aria-valuemax={limit ?? 0}
          aria-valuenow={Math.min(limit ?? 0, value ?? 0)}
          aria-valuetext={`${format(value ?? 0)} of ${format(limit ?? 0)}${configured ? ' configured' : ''}`}
        >
          <span className="resources__fill" style={{ width: `${String(percent)}%` }} />
        </span>
      )}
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

export function Resources({
  agentId,
  sandboxId,
  availability,
  extraReading,
  layout,
}: {
  readonly agentId?: string;
  readonly sandboxId: string;
  readonly availability: SandboxResourceAvailability;
  readonly extraReading?: ReactNode;
  readonly layout?: 'tiles';
}) {
  const client = useCmaClient();
  const runtimeVersion = availability.state === 'live' ? availability.runtimeVersion : undefined;
  const current = useAgentResourceReadings(client, agentId, sandboxId, runtimeVersion);
  const reading = current?.reading;
  const inactive = availability.state !== 'live';
  const missing =
    availability.state === 'paused'
      ? 'paused'
      : availability.state === 'checking'
        ? 'waiting'
        : 'unavailable';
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
    <section className="sandbox-instruments" aria-label="Sandbox resources">
      <div
        className={layout === 'tiles' ? 'resources resources--tiles' : 'resources'}
        aria-label="Resources"
      >
        <BoundedReading
          label="RAM"
          value={reading?.memory_bytes_used}
          limit={memoryObserved ? reading?.memory_bytes_limit : capacity?.memoryBytes}
          configured={!memoryObserved && capacity !== undefined}
          format={formatBytes}
          missing={
            inactive
              ? missing
              : reading === undefined && current?.error === undefined
                ? 'waiting'
                : 'not reported'
          }
        />
        <BoundedReading
          label="CPU"
          value={current?.cpu}
          limit={cpuObserved ? reading?.cpu_millis_limit : capacity?.cpuMillis}
          configured={!cpuObserved && capacity !== undefined}
          format={formatCores}
          missing={
            inactive
              ? missing
              : reading === undefined
                ? current?.error === undefined
                  ? 'waiting'
                  : 'not reported'
                : reading.cpu_usage_usec === null
                  ? 'not reported'
                  : 'measuring'
          }
        />
        <div className="resources__row">
          <span className="resources__figure">
            Network ·{' '}
            {inactive
              ? missing
              : reading?.received_bytes === undefined || reading.received_bytes === null
                ? 'not reported'
                : `↓ ${formatBytes(reading.received_bytes)}`}
            {reading?.sent_bytes === undefined || reading.sent_bytes === null
              ? ''
              : ` · ↑ ${formatBytes(reading.sent_bytes)}`}
          </span>
        </div>
        {extraReading}
      </div>
      <Presence>
        {notice === undefined ? null : (
          <AsyncStatus as="p" className="resources__status" live="polite">
            {notice}
          </AsyncStatus>
        )}
      </Presence>
    </section>
  );
}
