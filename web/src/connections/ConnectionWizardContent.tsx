import type { ComponentProps } from 'react';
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
  ...props
}: ComponentProps<typeof ConnectionWizardView> & {
  readonly dialogTitle: string;
  readonly openWhileChecking: boolean;
}) {
  const content = (
    <RouteContentBoundary
      resetKey={props.presentation}
      fallback={<RouteLoading label="Loading connection options" />}
    >
      <ConnectionWizardView {...props} />
    </RouteContentBoundary>
  );
  if (props.presentation === 'inline') return content;
  const { done, error, resumeRequired, report, forceSubscription, handoff } = props;
  const open =
    !done &&
    (openWhileChecking ||
      error !== undefined ||
      resumeRequired ||
      (report !== undefined && (!report.ready || forceSubscription || handoff !== undefined)));
  return (
    <Modal open={open} title={dialogTitle} onClose={props.cancel}>
      <div className={styles.body}>{content}</div>
    </Modal>
  );
}
