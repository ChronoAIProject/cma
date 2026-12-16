import { useId, useState } from 'react';
import { Tooltip } from '../ui/Tooltip';
import { Button } from '../ui/Button';
import {
  IconBranchOutline16,
  IconCloseOutline16,
  IconGithub16,
  IconRepositoryOutline16,
} from '../ui/icons';
import styles from './TaskComposer.module.css';
import { RepositoryDialog } from './RepositoryDialog';

interface RepositorySelection {
  readonly url: string;
  readonly reference: string;
  readonly onRemoveFocus?: () => void;
  readonly onChange: (url: string, reference: string) => void;
}

function repositoryName(url: string) {
  return (
    url
      .replace(/^https:\/\/github\.com\//, '')
      .replace(/\/$/, '')
      .replace(/\.git$/, '') || 'Repository'
  );
}

export function useRepositoryControls({
  visible,
  contextual,
  repositorySupported,
  ...selection
}: RepositorySelection & {
  readonly visible: boolean;
  readonly contextual: boolean;
  readonly repositorySupported?: boolean;
}) {
  const noticeId = useId();
  if (!visible) return { controls: null, notice: null };
  const retained = Boolean(selection.url || selection.reference);
  const checking = !contextual && repositorySupported === undefined;
  const reason = contextual
    ? 'Repository context is inherited. Start from Home to choose another repository.'
    : checking
      ? 'Checking repository support…'
      : repositorySupported === false
        ? 'Repository tasks are unavailable on this service.'
        : undefined;
  return {
    controls: (
      <>
        {!retained && <span className="task-home__divider" aria-hidden="true" />}
        <RepositoryChip {...selection} noticeId={reason ? noticeId : undefined} />
      </>
    ),
    notice: reason ? (
      retained ? (
        <div id={noticeId} className={styles.composerRepoReason}>
          <span>{repositoryName(selection.url)}</span>
          {' · '}
          <span>{selection.reference || 'default'}</span>
          <p>{reason}</p>
        </div>
      ) : (
        <p id={noticeId} className={checking ? 'sr-only' : styles.composerRepoReason}>
          {reason}
        </p>
      )
    ) : null,
  };
}

function RepositoryChip({
  url,
  reference,
  noticeId,
  onChange,
  onRemoveFocus,
}: RepositorySelection & { readonly noticeId?: string }) {
  const [editing, setEditing] = useState(false);
  const id = useId();
  const triggerId = `${id}-trigger`;
  const refId = `${id}-ref`;
  const focusTrigger = () =>
    requestAnimationFrame(() => document.getElementById(triggerId)?.focus());
  const name = repositoryName(url);
  const refLabel = reference || 'default';
  const retained = Boolean(url || reference);
  const remove = (
    <Button
      placement={styles.composerRemove}
      icon={<IconCloseOutline16 />}
      aria-label="Remove repository"
      aria-describedby={noticeId}
      onClick={() => {
        onChange('', '');
        if (noticeId && onRemoveFocus) requestAnimationFrame(onRemoveFocus);
        else focusTrigger();
      }}
    />
  );
  return (
    <>
      {retained ? (
        noticeId ? (
          remove
        ) : (
          <div className={`task-home__repo ${styles.composerRepo}`}>
            <div className={`task-home__repo-details ${styles.composerRepoDetails}`}>
              <Tooltip
                trigger={
                  <Button
                    id={triggerId}
                    placement={styles.composerRepoName}
                    icon={<IconGithub16 />}
                    aria-describedby={refId}
                    onClick={() => setEditing(true)}
                  >
                    <span className={styles.composerRepoValue}>{name}</span>
                  </Button>
                }
                className={styles.composerRepoTooltip!}
                placement="top start"
                hoverable
                dismissOnMenuFocus
              >
                <div>{name}</div>
                <div>{refLabel}</div>
              </Tooltip>
              <span className={`task-home__ref ${styles.composerRepoRef}`}>
                <IconBranchOutline16 aria-hidden="true" />
                <span id={refId} className={styles.composerRepoValue}>
                  {refLabel}
                </span>
              </span>
            </div>
            {remove}
          </div>
        )
      ) : (
        <Button
          id={triggerId}
          placement={styles.composerTool}
          icon={<IconRepositoryOutline16 />}
          disabled={noticeId !== undefined}
          aria-describedby={noticeId}
          onClick={() => setEditing(true)}
        >
          Add git repo
        </Button>
      )}
      {editing && !noticeId ? (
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
