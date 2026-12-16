import { useEffect, useId, type ReactNode, type RefCallback, type RefObject } from 'react';
import { Tooltip } from '../ui/Tooltip';
import { useAutosizeTextarea } from '../ui/useAutosizeTextarea';
import sizing from '../ui/AutosizeTextarea.module.css';
import { Button } from '../ui/Button';
import { IconArrowUpOutline16 } from '../ui/icons';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Skeleton } from '../ui/Skeleton';
import styles from './TaskComposer.module.css';

export function TaskComposerLoading({
  statusRef,
}: {
  readonly statusRef: RefCallback<HTMLParagraphElement>;
}) {
  return (
    <AsyncStatus
      as="section"
      live="polite"
      className={`task-home ${styles.composerLoading}`}
      data-task-home
      data-overview
    >
      <p ref={statusRef} tabIndex={0}>
        Loading Home
      </p>
      <Skeleton height={146} radius={18} />
    </AsyncStatus>
  );
}

export function TaskComposer({
  text,
  input,
  onComposerReady,
  validation,
  errorId,
  disabled,
  template = false,
  invalid = false,
  onChange,
  onClearTemplate,
  capacity,
  repositoryControls,
  repositoryNotice,
  children,
}: {
  readonly text: string;
  readonly input: RefObject<HTMLTextAreaElement | null>;
  readonly onComposerReady?: (target: HTMLTextAreaElement | null) => void;
  readonly validation?: string;
  readonly errorId: string;
  readonly disabled: boolean;
  readonly template?: boolean;
  readonly invalid?: boolean;
  readonly onChange: (text: string) => void;
  readonly onClearTemplate?: () => void;
  readonly capacity?: ReactNode;
  readonly repositoryControls: boolean;
  readonly repositoryNotice?: ReactNode;
  readonly children: ReactNode;
}) {
  const modifier = /Mac|iPhone|iPad/.test(navigator.userAgent) ? '⌘' : 'Ctrl';
  const shortcut = modifier === '⌘' ? 'Meta+Enter' : 'Control+Enter';
  const previewId = useId();
  const canSubmit = !disabled && !invalid && Boolean(text.trim());
  useAutosizeTextarea(input, template ? undefined : text);
  useEffect(() => {
    if (!onComposerReady || template) return;
    onComposerReady(input.current);
    return () => onComposerReady(null);
  }, [input, onComposerReady, template]);
  return (
    <div className={`task-home__composer ${styles.composer}`}>
      <div className={`task-home__panel ${styles.composerPanel}`}>
        {template ? (
          <div className="task-home__preview">
            <h2 id={previewId}>Task preview · read-only</h2>
            <div
              className="task-home__preview-text"
              role="region"
              data-task-preview
              aria-labelledby={previewId}
              aria-keyshortcuts={canSubmit ? shortcut : undefined}
              tabIndex={text ? 0 : undefined}
            >
              {text || 'Fill in the required fields above to generate the task preview.'}
            </div>
          </div>
        ) : (
          <textarea
            className={`task-home__input ${sizing.field} ${styles.field}`}
            aria-label="Your task"
            aria-keyshortcuts={shortcut}
            placeholder="Describe the job. It gets its own cloud computer to do it."
            ref={input}
            value={text}
            aria-invalid={validation !== undefined}
            aria-describedby={validation ? errorId : undefined}
            onChange={(event) => onChange(event.target.value)}
          />
        )}
        {repositoryNotice}
        <div
          className={`task-home__footer ${styles.composerFooter}`}
          data-repository-controls={repositoryControls || undefined}
        >
          {children}
          {template && onClearTemplate ? (
            <Button variant="ghost" placement="task-home__write" onClick={onClearTemplate}>
              Write a task without a template
            </Button>
          ) : null}
          <span className={`task-home__model ${styles.composerModel}`}>Default model</span>
          <div className={styles.composerSubmit} data-task-submit-group>
            {capacity}
            <Tooltip
              className={styles.tooltip!}
              placement="top end"
              disabledTrigger={!canSubmit}
              isDisabled={!canSubmit}
              dismissOnMenuFocus
              trigger={
                <Button
                  type="submit"
                  variant="primary"
                  placement="task-home__send"
                  aria-label="Start task"
                  aria-keyshortcuts={canSubmit ? shortcut : undefined}
                  icon={<IconArrowUpOutline16 />}
                  disabled={!canSubmit}
                >
                  {template ? 'Start task' : undefined}
                </Button>
              }
            >
              Start task ({modifier} ↵)
            </Tooltip>
          </div>
        </div>
      </div>
    </div>
  );
}
