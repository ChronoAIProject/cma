import { AsyncStatus } from '../../ui/AsyncStatus';
import type { SandboxResourceAvailability } from '../sandboxInput';
import { Button } from '../../ui/Button';

export function ComputerLifecycleNotice({
  availability,
  onOpenSandbox,
}: {
  readonly availability: Exclude<SandboxResourceAvailability, { state: 'live' }>;
  readonly onOpenSandbox?: () => void;
}) {
  return (
    <>
      <AsyncStatus kind="empty" message={availability.notice} />
      {availability.state === 'paused' && onOpenSandbox ? (
        <Button size="sm" onClick={onOpenSandbox}>
          Open Sandbox to resume
        </Button>
      ) : null}
    </>
  );
}
