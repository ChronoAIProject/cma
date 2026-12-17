import type { ReactNode, Ref } from 'react';
import { Button } from '../ui/Button';
import styles from './DocumentPageActions.module.css';

export function DocumentPageActions({
  owner,
  preview,
  onPreviewChange,
  commentsOpen,
  commentsButton,
  onToggleComments,
  children,
}: {
  readonly owner: boolean;
  readonly preview: boolean;
  readonly onPreviewChange: (preview: boolean) => void;
  readonly commentsOpen: boolean;
  readonly commentsButton: Ref<HTMLButtonElement>;
  readonly onToggleComments: () => void;
  readonly children: ReactNode;
}) {
  return (
    <div className={styles.actions}>
      {owner ? (
        <div className="document-workspace__mode" role="group" aria-label="Document mode">
          <Button
            variant="ghost"
            size="sm"
            aria-pressed={!preview}
            onClick={() => onPreviewChange(false)}
          >
            Edit
          </Button>
          <Button
            variant="ghost"
            size="sm"
            aria-pressed={preview}
            onClick={() => onPreviewChange(true)}
          >
            Preview
          </Button>
        </div>
      ) : null}
      <Button
        variant="outline"
        size="sm"
        ref={commentsButton}
        placement={styles.commentsToggle}
        aria-expanded={commentsOpen}
        onClick={onToggleComments}
      >
        Comments
      </Button>
      {children}
    </div>
  );
}
