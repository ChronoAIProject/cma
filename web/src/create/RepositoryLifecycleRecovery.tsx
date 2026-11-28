import { useState } from 'react';
import type { AgentLifecycleOperationView } from '../api/client';
import { RepositoryConnectionRepair } from '../connections/RepositoryConnectionRepair';
import { Button } from '../ui/Button';
import { Modal } from '../ui/Modal';
import type { useLifecycleIntent } from './lifecycleIntent';

type Recovery = NonNullable<ReturnType<typeof useLifecycleIntent>['repositoryRecovery']>;
type Connection = NonNullable<AgentLifecycleOperationView['connection']>;

interface Props {
  readonly owner: string;
  readonly connection: Connection;
  readonly recovery: Recovery;
  readonly pending: boolean;
  readonly onAccepted?: () => void;
}

export function RepositoryLifecycleRecovery(props: Props) {
  return <RecoveryPanel key={JSON.stringify([props.owner, props.recovery.waitToken])} {...props} />;
}

function RecoveryPanel({ owner, connection, recovery, pending, onAccepted }: Props) {
  const [selected, setSelected] = useState<string>();
  const [message, setMessage] = useState<string>();
  const confirm = async () => {
    if (!selected) return;
    setMessage(undefined);
    const result = await recovery.verify(recovery.id, recovery.waitToken, selected);
    if (result === 'accepted') onAccepted?.();
    else {
      setSelected(undefined);
      setMessage(
        result === 'unknown'
          ? 'Verification could not be confirmed. Checking your original task.'
          : 'This connection could not continue the task. Review the latest status before trying again.',
      );
    }
  };

  return (
    <>
      <RepositoryConnectionRepair
        owner={owner}
        {...connection}
        pending={pending}
        recovery={{
          policy: 'verify-repository',
          id: selected,
          disabled: pending,
          onSelect: setSelected,
        }}
      />
      {message ? <p role="status">{message}</p> : null}
      <Button disabled={!selected || pending} onClick={() => void confirm()}>
        Verify and continue original task
      </Button>
    </>
  );
}

export function RepositoryRecoveryDialog({ onClose, ...props }: Props & { onClose: () => void }) {
  return (
    <Modal open title="Verify GitHub connection" onClose={onClose}>
      <RepositoryLifecycleRecovery {...props} onAccepted={onClose} />
    </Modal>
  );
}

export function TaskRepositoryRecovery({
  owner,
  lifecycle,
}: {
  readonly owner?: string;
  readonly lifecycle: ReturnType<typeof useLifecycleIntent>;
}) {
  const [opened, setOpened] = useState<string>();
  const { connection, repositoryRecovery: recovery } = lifecycle;
  if (!owner || !connection) return null;
  const pending = lifecycle.pending || lifecycle.blocked;
  if (recovery) {
    const props = { owner, connection, recovery, pending };
    if (connection.repository_access) return <RepositoryLifecycleRecovery {...props} />;
    const dialogKey = JSON.stringify([owner, recovery.waitToken]);
    return (
      <>
        <Button disabled={pending} onClick={() => setOpened(dialogKey)}>
          Choose a GitHub connection
        </Button>
        {opened === dialogKey ? (
          <RepositoryRecoveryDialog {...props} onClose={() => setOpened(undefined)} />
        ) : null}
      </>
    );
  }
  return connection.repository_access ? (
    <RepositoryConnectionRepair
      owner={owner}
      {...connection}
      pending={pending}
      onRecheck={() => void lifecycle.submit()}
    />
  ) : null;
}
