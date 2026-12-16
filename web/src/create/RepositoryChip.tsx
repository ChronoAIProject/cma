import { useId, useState } from 'react';
import { Button } from '../ui/Button';
import { Tooltip } from '../ui/Tooltip';
import {
  IconBranchOutline16,
  IconCloseOutline16,
  IconGithub16,
  IconRepositoryOutline16,
} from '../ui/icons';
import { RepositoryDialog } from './RepositoryDialog';
import styles from './TaskComposer.module.css';

export function RepositoryChip({
  url,
  reference,
  unavailableReason,
  checking = false,
  onChange,
}: {
  readonly url: string;
  readonly reference: string;
  readonly unavailableReason?: string;
  readonly checking?: boolean;
  readonly onChange: (url: string, reference: string) => void;
}) {
  const [editing, setEditing] = useState(false);
  const reasonId = useId();
  const refId = `${reasonId}-ref`;
  const triggerId = `${reasonId}-trigger`;
  const focusTrigger = () =>
    requestAnimationFrame(() => document.getElementById(triggerId)?.focus());
  const name = url
    .replace(/^https:\/\/github\.com\//, '')
    .replace(/\/$/, '')
    .replace(/\.git$/, '');
  const ref = reference || 'default';
  return (
    <>
      {url || reference ? (
        <div className={`task-home__repo ${styles.repo}`}>
          <Tooltip
            className={styles.tooltip!}
            disabledTrigger={Boolean(unavailableReason)}
            hoverable
            dismissOnMenuFocus
            trigger={
              <Button
                id={triggerId}
                placement={`task-home__repo-name ${styles.repoButton}`}
                icon={<IconGithub16 />}
                disabled={Boolean(unavailableReason)}
                aria-describedby={unavailableReason ? `${refId} ${reasonId}` : refId}
                onClick={() => setEditing(true)}
              >
                <span className={styles.repoName}>{name || 'Repository'}</span>
              </Button>
            }
          >
            {name || 'Repository'} · {ref}
          </Tooltip>
          <span className={`task-home__ref ${styles.ref}`}>
            <IconBranchOutline16 />
            <span id={refId} className={styles.refName}>
              {ref}
            </span>
          </span>
          <Button
            placement="task-home__remove"
            icon={<IconCloseOutline16 />}
            aria-label="Remove repository"
            onClick={() => {
              onChange('', '');
              focusTrigger();
            }}
          />
        </div>
      ) : (
        <Button
          id={triggerId}
          placement="task-home__tool"
          icon={<IconRepositoryOutline16 />}
          disabled={Boolean(unavailableReason)}
          aria-describedby={unavailableReason ? reasonId : undefined}
          onClick={() => setEditing(true)}
        >
          Add git repo
        </Button>
      )}
      {unavailableReason ? (
        <p className={checking ? 'sr-only' : 'task-home__repository-reason'} id={reasonId}>
          {unavailableReason}
        </p>
      ) : null}
      {editing && !unavailableReason ? (
        <RepositoryDialog
          url={url}
          reference={reference}
          onSave={(url, reference) => {
            onChange(url, reference);
            focusTrigger();
          }}
          onClose={() => setEditing(false)}
        />
      ) : null}
    </>
  );
}
