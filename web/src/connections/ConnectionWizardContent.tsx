import { useLayoutEffect, type ComponentProps } from 'react';
import { lazyRoute } from '../routing/lazyRoute';
import { RouteContentBoundary, RouteLoading } from '../routing/RouteBoundary';
import { Modal } from '../ui/Modal';
import styles from './ConnectionWizard.module.css';

const ConnectionWizardView = lazyRoute(() =>
  import('./ConnectionWizardView').then((module) => ({ default: module.ConnectionWizardView })),
);

export function ConnectionWizardContent({
  dialogTitle,
  openWhileChecking,
  onDialogOpen,
  ...props
}: ComponentProps<typeof ConnectionWizardView> & {
  readonly dialogTitle: string;
  readonly openWhileChecking: boolean;
  readonly onDialogOpen?: () => void;
}) {
  const content = (
    <RouteContentBoundary
      resetKey={props.presentation}
      fallback={<RouteLoading label="Loading connection options" />}
    >
      <ConnectionWizardView {...props} />
    </RouteContentBoundary>
  );
  const { presentation, done, error, resumeRequired, report, forceSubscription, handoff } = props;
  const open =
    presentation === 'dialog' &&
    !done &&
    (openWhileChecking ||
      (error !== undefined && onDialogOpen === undefined) ||
      resumeRequired ||
      (report !== undefined && (!report.ready || forceSubscription || handoff !== undefined)));
  useLayoutEffect(() => {
    if (open) onDialogOpen?.();
  }, [open, onDialogOpen]);
  if (presentation === 'inline') return content;
  return (
    <Modal open={open} title={dialogTitle} onClose={props.cancel}>
      <div className={styles.body}>{content}</div>
    </Modal>
  );
}
