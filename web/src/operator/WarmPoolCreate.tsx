import { useRef, useState } from 'react';
import {
  ApiError,
  type ConfigureWarmPoolBody,
  type ConfiguredWarmPool,
  type WarmPoolView,
} from '@cma/client';
import { Button } from '../ui/Button';
import { Picker } from '../ui/Picker';
import type { OperatorClient } from '../api/operator';
import { operatorFailure, type OperatorFailure } from '../data/operator/failure';
import { FailureNotice } from './records';
import { warmPoolSizeLabel } from './warmPoolLabels';
import { validPoolNumber, WarmPoolNumber } from './WarmPoolFields';
import { WarmPoolImage } from './WarmPoolImage';
import styles from './WarmPools.module.css';

type Runtime = NonNullable<ConfigureWarmPoolBody['runtime']>;
interface RuntimeOption {
  readonly value: Runtime;
  readonly label: string;
  readonly image: string;
  readonly version: string | undefined;
  readonly selected: WarmPoolView | null | undefined;
}
interface CreateProps {
  readonly client: OperatorClient;
  readonly runtimes: readonly RuntimeOption[];
  readonly cpuMillis: number;
  readonly memoryMib: number;
  readonly onResult: (runtime: Runtime, receipt: ConfiguredWarmPool) => void;
}

export function WarmPoolCreate(props: CreateProps) {
  const [choice, setChoice] = useState<Runtime>('standard');
  const known = props.runtimes.filter((item) => item.selected !== undefined);
  const active = known.find((item) => item.value === choice) ?? known[0];
  return (
    <details className={styles.disclosure} hidden={!active}>
      {active && <summary>Configure a warm pool</summary>}
      {props.runtimes.map((runtime) => (
        <CreateForm
          key={runtime.value}
          {...props}
          runtimes={known}
          runtime={runtime}
          visible={runtime === active}
          onChoose={setChoice}
        />
      ))}
    </details>
  );
}

function CreateForm({
  client,
  runtimes,
  runtime,
  onChoose,
  visible,
  cpuMillis,
  memoryMib,
  onResult,
}: CreateProps & {
  readonly runtime: RuntimeOption;
  readonly visible: boolean;
  readonly onChoose: (value: Runtime) => void;
}) {
  const image = runtime.image;
  const selected = runtime.selected;
  const [cpu, setCpu] = useState(
    selected
      ? String(selected.cpu_millis)
      : runtime.value === 'standard' && cpuMillis > 0
        ? String(cpuMillis)
        : '',
  );
  const [memory, setMemory] = useState(
    selected
      ? String(selected.memory_mib)
      : runtime.value === 'standard' && memoryMib > 0
        ? String(memoryMib)
        : '',
  );
  const [target, setTarget] = useState('2');
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<OperatorFailure>();
  const [pending, setPending] = useState<{
    body: ConfigureWarmPoolBody;
    key: string;
    image: string;
  }>();
  const submitting = useRef(false);
  if (!visible || selected === undefined) return null;
  const valid =
    validPoolNumber(cpu, 1, 1_048_576) &&
    validPoolNumber(memory, 1, 1_048_576) &&
    validPoolNumber(target, 1);
  const matchesSize =
    selected?.cpu_millis === Number(cpu) &&
    selected.memory_mib === Number(memory) &&
    selected.image === image;
  const confirmLabel = selected
    ? matchesSize
      ? 'Configure pool'
      : 'Create and replace pool'
    : 'Save pool target';
  async function save() {
    if (submitting.current || (!pending && (!valid || !image))) return;
    const request = pending ?? {
      body: {
        runtime: runtime.value,
        cpu_millis: Number(cpu),
        memory_mib: Number(memory),
        target_replicas: Number(target),
      },
      key: crypto.randomUUID(),
      image,
    };
    submitting.current = true;
    setPending(request);
    setBusy(true);
    setFailure(undefined);
    try {
      const receipt = await client.admin.configureWarmPool(request.body, {
        idempotencyKey: request.key,
      });
      setPending(undefined);
      onResult(runtime.value, receipt);
    } catch (error) {
      if (
        error instanceof ApiError &&
        error.status >= 400 &&
        error.status < 500 &&
        error.status !== 408
      )
        setPending(undefined);
      setFailure(operatorFailure(error));
    } finally {
      submitting.current = false;
      setBusy(false);
    }
  }
  return (
    <form
      onSubmit={(event) => {
        event.preventDefault();
        void save();
      }}
    >
      <p className="operator-notice">
        This pool sets the CPU and memory for new Agents on the selected runtime.
      </p>
      <div className={styles.runtimeChoice}>
        <Picker
          label="Runtime"
          value={runtime.value}
          options={runtimes}
          onChange={onChoose}
          disabled={busy || pending !== undefined}
        />
        <WarmPoolImage
          image={pending?.image || image}
          version={pending && pending.image !== image ? undefined : runtime.version}
          context="Configure a warm pool"
        />
      </div>
      <div className={styles.fields}>
        <WarmPoolNumber
          label="CPU (millicores)"
          value={cpu}
          onChange={setCpu}
          minimum={1}
          maximum={1_048_576}
          disabled={busy || pending !== undefined}
        />
        <WarmPoolNumber
          label="Memory (MiB)"
          value={memory}
          onChange={setMemory}
          minimum={1}
          maximum={1_048_576}
          disabled={busy || pending !== undefined}
        />
        <WarmPoolNumber
          label="Ready Sandbox target"
          minimum={1}
          value={target}
          onChange={setTarget}
          disabled={busy || pending !== undefined}
        />
      </div>
      {selected && (
        <p className="operator-notice">
          {pending
            ? 'Currently enabled pool'
            : matchesSize
              ? 'This size matches the current pool'
              : 'Creating this pool disables the current pool'}{' '}
          {selected.id.length <= 16 ? selected.id : `…${selected.id.slice(-8)}`} (
          {warmPoolSizeLabel(selected)}, target {selected.target_replicas}, Ready{' '}
          {(selected.observed ? selected.ready_replicas : null) ?? 'unknown'}).
          {!pending &&
            (matchesSize
              ? ' The same definition keeps this pool. A different definition disables it.'
              : ' Its spares drain and claimed Sandboxes keep running.')}
        </p>
      )}
      <FailureNotice failure={failure} />
      {pending && !busy ? (
        <p role="status">
          The result is unconfirmed. Retry keeps the original resources and request identity. A
          replay returns the original result.
        </p>
      ) : null}
      <div className="operator-actions">
        <Button type="submit" variant="primary" disabled={busy || (!pending && (!valid || !image))}>
          {busy ? 'Saving target…' : pending ? 'Retry same request' : confirmLabel}
        </Button>
      </div>
    </form>
  );
}
