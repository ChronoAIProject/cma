import { AsyncStatus } from '../ui/AsyncStatus';
import { useId, useRef, useState } from 'react';
import { ApiError } from '../api-client/errors';
import type { PartitionInspection } from '../api-client/cmaeg/types';
import { Button } from '../ui/Button';
import { Input } from '../ui/Input';
import { FormField } from '../ui/forms/FormField';
import { fieldState } from '../ui/forms/fieldBinding';
import type { Denied } from './client';
import { usePartitionRead } from '../data/services/partitions';

type Check =
  | { kind: 'idle' | 'unavailable' | 'failed' | 'stale' }
  | { kind: 'loading'; version: number; consumer: string }
  | {
      kind: 'observed';
      inspection: PartitionInspection;
      version: number;
      key: string;
      authority: ReturnType<typeof usePartitionRead>['authority'];
    };

type Consumer = { id: string; label: string };

const drift = (value?: boolean) =>
  value === undefined ? 'Not observed' : value ? 'Different' : 'Consistent';

function observations(value: PartitionInspection, key: string) {
  const mapping = value.mapping;
  const assigned = value.assigned_profile_digest ?? mapping.profile_drift?.assigned_profile_digest;
  const actual = mapping.profile_drift;
  const desired = value.desired_profile_drift;
  const consistentAssignment =
    !actual ||
    !value.assigned_profile_digest ||
    value.assigned_profile_digest === actual.assigned_profile_digest;
  return (
    <div>
      <AsyncStatus as="p" live="polite">
        Partition <strong>{key}</strong> · {mapping.state} · Agent{' '}
        {mapping.agent_status ?? 'status not observed'}.
        {' Independent observation. Channel version and observation time were not reported.'}
      </AsyncStatus>
      {!consistentAssignment ? (
        <p role="alert">
          The comparison could not be matched to the current configuration. Check the partition
          again after refreshing the channel.
        </p>
      ) : (
        <div className="profile-revision-grid profile-revision-grid--comparison">
          <section>
            <h4>Assigned configuration</h4>
            <p>{assigned || 'Digest unknown'}</p>
          </section>
          <section>
            <h4>Agent vs assigned</h4>
            <DriftFields prompt={actual?.prompt} skills={actual?.skills} model={actual?.model} />
          </section>
          <section>
            <h4>Agent vs future default</h4>
            {desired ? <p>{desired.profile_digest}</p> : null}
            <DriftFields prompt={desired?.prompt} skills={desired?.skills} model={desired?.model} />
            <dl className="profile-revision-facts">
              <div>
                <dt>Service scope</dt>
                <dd>{drift(desired?.service_scope)}</dd>
              </div>
            </dl>
          </section>
        </div>
      )}
    </div>
  );
}

function DriftFields({
  prompt,
  skills,
  model,
}: {
  prompt?: boolean;
  skills?: boolean;
  model?: boolean;
}) {
  return (
    <dl className="profile-revision-facts">
      <div>
        <dt>Prompt</dt>
        <dd>{drift(prompt)}</dd>
      </div>
      <div>
        <dt>Skills</dt>
        <dd>{drift(skills)}</dd>
      </div>
      <div>
        <dt>Model</dt>
        <dd>{drift(model)}</dd>
      </div>
    </dl>
  );
}

export function PartitionComparison({
  channelId,
  record,
  subject,
  version,
  active,
  consumers,
  denied,
}: {
  channelId: string;
  record: string;
  subject: string;
  version: number;
  active: boolean;
  consumers: readonly Consumer[];
  denied: Denied;
}) {
  const headingId = useId();
  const [partitionKey, setPartitionKey] = useState('');
  const [selection, setSelection] = useState('default');
  const [check, setCheck] = useState<Check>({ kind: 'idle' });
  const request = useRef<number | undefined>(undefined);
  const nextRequest = useRef(0);
  const consumer = consumers.some(({ id }) => id === selection) ? selection : 'default';
  const partition = usePartitionRead(
    { subject, record, channel: channelId, version, consumer },
    'comparison',
    active,
  );
  const checking =
    check.kind === 'loading' && check.version === version && check.consumer === consumer;
  const keyError =
    new TextEncoder().encode(partitionKey).length > 8192
      ? 'Partition key must be at most 8192 bytes in UTF-8.'
      : undefined;
  const validKey = partitionKey.length > 0 && !keyError;

  async function inspect() {
    if (request.current || !partition.enabled || !validKey) return;
    const attempt = ++nextRequest.current;
    request.current = attempt;
    setCheck({ kind: 'loading', version, consumer });
    try {
      const inspection = await partition.read(partitionKey, consumer);
      if (request.current !== attempt) return;
      if (!inspection) {
        setCheck({ kind: 'idle' });
        return;
      }
      setCheck(
        inspection.consumer_id !== consumer
          ? { kind: 'failed' }
          : {
              kind: 'observed',
              inspection,
              version,
              key: partitionKey,
              authority: partition.authority,
            },
      );
    } catch (error) {
      if (request.current !== attempt) return;
      const status = error instanceof ApiError ? error.status : undefined;
      if (status === 401 || status === 403) denied(status);
      setCheck({
        kind: status === 404 ? 'unavailable' : status === 409 ? 'stale' : 'failed',
      });
    } finally {
      if (request.current === attempt) request.current = undefined;
    }
  }

  return (
    <section className="profile-revision-comparison" aria-labelledby={headingId}>
      <h3 id={headingId}>Check a partition</h3>
      <form
        className="profile-revision-form"
        onSubmit={(event) => {
          event.preventDefault();
          void inspect();
        }}
      >
        <FormField
          label="Partition key"
          className="channel-value-field"
          errorClassName="channel-field-error"
          revision={partitionKey}
          state={fieldState(partitionKey, keyError)}
        >
          {(binding) => (
            <Input
              {...binding}
              value={partitionKey}
              readOnly={checking}
              onChange={(event) => {
                setPartitionKey(event.target.value);
                setCheck({ kind: 'idle' });
              }}
            />
          )}
        </FormField>
        <label>
          Consumer
          <select
            value={consumer}
            aria-disabled={checking}
            onChange={(event) => {
              if (request.current) return;
              setSelection(event.target.value);
              setCheck({ kind: 'idle' });
            }}
          >
            {consumers.map(({ id, label }) => (
              <option key={id} value={id}>
                {label}
              </option>
            ))}
          </select>
        </label>
        <Button
          type="submit"
          variant="outline"
          aria-disabled={checking || !partition.enabled || !validKey}
        >
          Check partition
        </Button>
      </form>
      {checking ? <AsyncStatus kind="loading" message="Checking partition…" /> : null}
      {partition.enabled && check.kind === 'observed' && check.authority === partition.authority ? (
        check.version === version && check.inspection.consumer_id === consumer ? (
          observations(check.inspection, check.key)
        ) : (
          <AsyncStatus
            kind="refresh"
            message="The channel version changed. Check the partition again for a fresh comparison."
          />
        )
      ) : null}
      {check.kind === 'unavailable' ? (
        <p role="alert">
          No mapping was returned. The partition’s assignment and Agent state are unknown.
        </p>
      ) : null}
      {check.kind === 'failed' || check.kind === 'stale' ? (
        <p role="alert">
          The partition could not be verified. Check it again for a fresh observation.
        </p>
      ) : null}
    </section>
  );
}
