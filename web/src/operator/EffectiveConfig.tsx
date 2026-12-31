import { useId, useState } from 'react';
import { ApiError, type EffectiveConfigService, type EffectiveConfigSnapshot } from '@cma/client';
import { Button } from '../ui/Button';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Picker } from '../ui/Picker';
import { IconRefreshOutline16 } from '../ui/icons';
import type { OperatorClient } from '../api/operator';
import { WebBuildEvidence } from './WebBuildEvidence';
import { EffectiveConfigSnapshotView } from './EffectiveConfigSnapshotView';
import { useEffectiveConfig } from '../data/operator/reads';
import './EffectiveConfig.css';
import styles from './EffectiveConfig.module.css';

const services = [
  { value: 'agent-manager', label: 'Agent Manager' },
  { value: 'event-gateway', label: 'Event Gateway' },
] as const;

type Result =
  | { readonly kind: 'ready'; readonly snapshot: EffectiveConfigSnapshot }
  | { readonly kind: 'denied' | 'unsupported' | 'unavailable' | 'failed' };

function failure(error: unknown): Result {
  if (error instanceof ApiError) {
    if (error.status === 401 || error.status === 403) return { kind: 'denied' };
    if (error.code === 'effective_config_unavailable') return { kind: 'unavailable' };
  }
  return { kind: 'failed' };
}

function snapshotStatus(result: Result | undefined, serviceLabel: string): string {
  switch (result?.kind) {
    case undefined:
      return `Reading ${serviceLabel} startup configuration…`;
    case 'denied':
      return 'This account does not have permission to read this startup snapshot.';
    case 'unsupported':
      return `${serviceLabel} startup snapshot is not available on this server.`;
    case 'unavailable':
      return `${serviceLabel} startup snapshot is unavailable. The service may still be rolling out.`;
    case 'failed':
      return 'Could not read the startup snapshot. Refresh to try again.';
    case 'ready':
      return result.snapshot.settings.length === 0 && result.snapshot.effects.length === 0
        ? 'No settings were reported in this snapshot.'
        : `${serviceLabel} startup snapshot loaded.`;
  }
}

type EffectiveConfigClient = {
  readonly admin: Pick<OperatorClient['admin'], 'readEffectiveConfig'>;
};

export function EffectiveConfig({ client }: { readonly client: EffectiveConfigClient }) {
  const [service, setService] = useState<EffectiveConfigService>('agent-manager');
  const query = useEffectiveConfig(client, service);
  const serviceLabel = services.find(({ value }) => value === service)!.label;
  const statusId = useId();
  let result: Result | undefined;
  if (!query.isFetching) {
    if (query.error !== null) result = failure(query.error);
    else if (query.data === null) result = { kind: 'unsupported' };
    else if (query.data !== undefined) {
      result = { kind: 'ready', snapshot: query.data };
    }
  }
  const unavailable =
    result === undefined || result.kind === 'denied' || result.kind === 'unsupported';
  // Preserve scroll position during a refresh without carrying rows across services or errors.
  const snapshot = query.error === null && query.data?.service === service ? query.data : undefined;

  return (
    <section
      className={`operator-settings ${styles.snapshot}`}
      aria-label="Effective configuration"
    >
      <h2>Effective configuration</h2>
      <p className="operator-notice">
        Read-only settings captured when a service instance started. Current runtime settings can
        differ. Sensitive values are masked.
      </p>
      <div className={styles.toolbar}>
        <div className={styles.service}>
          <span aria-hidden="true">Service</span>
          <Picker
            label="Configuration service"
            value={service}
            options={services}
            onChange={setService}
          />
        </div>
        <Button
          variant="outline"
          icon={<IconRefreshOutline16 />}
          aria-describedby={statusId}
          aria-disabled={unavailable || undefined}
          tabIndex={unavailable ? -1 : undefined}
          onClick={() => {
            if (!unavailable) void query.refetch();
          }}
        >
          Refresh snapshot
        </Button>
      </div>
      <AsyncStatus
        as="p"
        id={statusId}
        live="polite"
        aria-atomic="true"
        className="operator-notice"
      >
        {snapshotStatus(result, serviceLabel)}
      </AsyncStatus>
      {snapshot ? (
        <EffectiveConfigSnapshotView
          key={service}
          snapshot={snapshot}
          serviceLabel={serviceLabel}
        />
      ) : null}
      <WebBuildEvidence />
    </section>
  );
}
