import { useEffect, useId, useState } from 'react';
import { ApiError, type EffectiveConfigService, type EffectiveConfigSnapshot } from '@cma/client';
import { Button } from '../ui/Button';
import { Picker } from '../ui/Picker';
import type { OperatorClient } from './client';
import { EffectiveConfigSnapshotView } from './EffectiveConfigSnapshotView';
import './EffectiveConfig.css';

const services = [
  { value: 'agent-manager', label: 'Agent Manager' },
  { value: 'event-gateway', label: 'Event Gateway' },
] as const;

type Result =
  | { readonly kind: 'ready'; readonly snapshot: EffectiveConfigSnapshot }
  | { readonly kind: 'denied' | 'unavailable' | 'failed' };

function failure(error: unknown): Result {
  if (error instanceof ApiError) {
    if (error.status === 401 || error.status === 403) return { kind: 'denied' };
    if (error.status === 404 || error.code === 'effective_config_unavailable')
      return { kind: 'unavailable' };
  }
  return { kind: 'failed' };
}

function snapshotStatus(result: Result | undefined, serviceLabel: string): string {
  switch (result?.kind) {
    case undefined:
      return `Reading ${serviceLabel} startup configuration…`;
    case 'denied':
      return 'This account does not have permission to read this startup snapshot.';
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
  const [attempt, refresh] = useState(0);
  const [read, setRead] = useState<{
    client: EffectiveConfigClient;
    service: EffectiveConfigService;
    attempt: number;
    result: Result;
  }>();
  const serviceLabel = services.find(({ value }) => value === service)!.label;
  const statusId = useId();
  const result =
    read?.client === client && read.service === service && read.attempt === attempt
      ? read.result
      : undefined;
  const unavailable = result === undefined || result.kind === 'denied';

  useEffect(() => {
    const controller = new AbortController();
    const settle = (result: Result) => {
      if (!controller.signal.aborted) setRead({ client, service, attempt, result });
    };
    void client.admin.readEffectiveConfig(service, { signal: controller.signal }).then(
      (snapshot) => settle({ kind: 'ready', snapshot }),
      (error: unknown) => settle(failure(error)),
    );
    return () => controller.abort();
  }, [client, service, attempt]);

  return (
    <section className="operator-settings" aria-label="Effective configuration">
      <h2>Effective configuration</h2>
      <p className="operator-notice">
        Read-only settings captured when a service instance started. Current runtime settings can
        differ. Sensitive values are masked.
      </p>
      <div className="operator-actions">
        <Picker
          label="Configuration service"
          value={service}
          options={services}
          onChange={(next) => {
            if (next === service) return;
            setService(next);
            refresh((value) => value + 1);
          }}
        />
        <Button
          variant="outline"
          aria-describedby={statusId}
          aria-disabled={unavailable || undefined}
          tabIndex={unavailable ? -1 : undefined}
          onClick={() => {
            if (!unavailable) refresh((value) => value + 1);
          }}
        >
          Refresh snapshot
        </Button>
      </div>
      <p id={statusId} role="status" aria-atomic="true" className="operator-notice">
        {snapshotStatus(result, serviceLabel)}
      </p>
      {result?.kind === 'ready' ? (
        <EffectiveConfigSnapshotView snapshot={result.snapshot} serviceLabel={serviceLabel} />
      ) : null}
    </section>
  );
}
