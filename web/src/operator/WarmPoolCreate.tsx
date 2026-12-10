import { useRef, useState } from 'react';
import { ApiError, type ConfigureWarmPoolBody } from '@cma/client';
import { Button } from '../ui/Button';
import { Picker } from '../ui/Picker';
import type { OperatorClient } from './client';
import { operatorFailure, type OperatorFailure } from './failure';
import { FailureNotice } from './records';
import { validPoolNumber, WarmPoolNumber } from './WarmPoolFields';

type Runtime = NonNullable<ConfigureWarmPoolBody['runtime']>;
interface RuntimeOption {
  readonly value: Runtime;
  readonly label: string;
  readonly image: string;
}
interface CreateProps {
  readonly client: OperatorClient;
  readonly runtimes: readonly RuntimeOption[];
  readonly cpuMillis: number;
  readonly memoryMib: number;
  readonly onResult: (runtime: Runtime, message: string) => void;
}

export function WarmPoolCreate(props: CreateProps) {
  const [choice, setChoice] = useState<Runtime>('standard');
  const runtime = props.runtimes.find((item) => item.value === choice) ?? props.runtimes[0];
  if (!runtime) return null;
  return (
    <details className="warm-pool-create">
      <summary>Configure a warm pool</summary>
      <CreateForm key={runtime.value} {...props} runtime={runtime} onChoose={setChoice} />
    </details>
  );
}

function CreateForm({
  client,
  runtimes,
  runtime,
  onChoose,
  cpuMillis,
  memoryMib,
  onResult,
}: CreateProps & { readonly runtime: RuntimeOption; readonly onChoose: (value: Runtime) => void }) {
  const image = runtime.image;
  const [cpu, setCpu] = useState(
    runtime.value === 'standard' && cpuMillis > 0 ? String(cpuMillis) : '',
  );
  const [memory, setMemory] = useState(
    runtime.value === 'standard' && memoryMib > 0 ? String(memoryMib) : '',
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
  const valid =
    validPoolNumber(cpu, 1, 1_048_576) &&
    validPoolNumber(memory, 1, 1_048_576) &&
    validPoolNumber(target, 1);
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
      await client.admin.configureWarmPool(request.body, {
        idempotencyKey: request.key,
      });
      setPending(undefined);
      onResult(
        runtime.value,
        'Pool target saved. Ready capacity updates after the controller applies it.',
      );
    } catch (error) {
      if (
        error instanceof ApiError &&
        error.status >= 400 &&
        error.status < 500 &&
        error.status !== 408
      )
        setPending(undefined);
      if (error instanceof ApiError && error.status === 409 && error.code === 'warm_pool_active') {
        onResult(runtime.value, 'Disable the current pool first.');
      } else {
        setFailure(operatorFailure(error));
      }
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
      <Picker
        label="Runtime"
        value={runtime.value}
        options={runtimes}
        onChange={onChoose}
        disabled={busy || pending !== undefined}
      />
      <div className="warm-pool-image">
        <span>System runtime image</span>
        <code>{pending?.image || image || 'No runtime image configured'}</code>
      </div>
      <div className="operator-settings-grid">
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
      <FailureNotice failure={failure} />
      {pending && !busy ? (
        <p role="status">
          The result is unconfirmed. Retry keeps the original resources and request identity.
        </p>
      ) : null}
      <div className="operator-actions">
        <Button type="submit" variant="primary" disabled={busy || (!pending && (!valid || !image))}>
          {busy ? 'Saving target…' : pending ? 'Retry same request' : 'Save pool target'}
        </Button>
      </div>
    </form>
  );
}
