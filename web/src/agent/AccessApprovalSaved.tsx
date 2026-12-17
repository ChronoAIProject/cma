import { useLayoutEffect, useRef, useState } from 'react';
import type { SandboxStatus } from '../api/types';
import { AsyncStatus } from '../ui/AsyncStatus';
import { PressButton } from '../ui/Button';
import { Disclosure, DisclosurePanel } from '../ui/Disclosure';
import { Modal } from '../ui/Modal';
import type { AccessApprovalResume } from './accessApprovalEnvironment';
import type { ApprovedScope } from './accessPresentation';
import styles from './AccessRequestDialog.module.css';

export function AccessApprovalSaved({
  sandboxStatus,
  scope,
  failure,
  resume,
  onClose,
  getReturnFocus,
}: {
  readonly sandboxStatus?: SandboxStatus;
  readonly scope?: ApprovedScope;
  readonly failure?: { readonly needsNewRequest: boolean };
  readonly resume?: AccessApprovalResume;
  readonly onClose: () => void;
  readonly getReturnFocus: () => HTMLElement | null;
}) {
  const [attempt, setAttempt] = useState(false);
  const cancelAttempt = useRef<() => void>(undefined);
  const eligible = !failure && sandboxStatus === 'paused' && resume !== undefined;
  if (attempt && (!eligible || !resume.busy)) setAttempt(false);
  useLayoutEffect(() => () => cancelAttempt.current?.(), [eligible]);
  useLayoutEffect(() => {
    if (!attempt) cancelAttempt.current = undefined;
  }, [attempt]);
  const title = failure
    ? 'Access update failed'
    : sandboxStatus === 'active'
      ? 'Applying access'
      : 'Approval saved';

  return (
    <Modal
      open
      title={title}
      headless
      placement={styles.approval}
      onClose={onClose}
      recoverFocusOnContentChange
      getReturnFocus={getReturnFocus}
    >
      <div className={styles.approvalBody}>
        <div>
          <h2
            className={failure ? styles.failureHeading : undefined}
            tabIndex={-1}
            data-initial-focus="true"
          >
            {title}
          </h2>
          <AsyncStatus
            kind={failure ? 'error' : 'refresh'}
            message={title}
            className={styles.announcement}
          />
          {failure ? (
            failure.needsNewRequest ? (
              <p>Ask your Agent for a new access request.</p>
            ) : null
          ) : sandboxStatus === 'paused' ? (
            <p>Resume the Sandbox to apply access.</p>
          ) : null}
        </div>
        {failure ? null : scope ? (
          <ApprovedServices scope={scope} />
        ) : (
          <p className={styles.scopeNote}>Service details unavailable.</p>
        )}
      </div>
      <footer className={styles.approvalFooter}>
        <PressButton variant="outline" size="responsive" onPress={onClose}>
          {failure ? 'Dismiss' : 'Close'}
        </PressButton>
        {eligible && (!resume.busy || attempt) ? (
          <PressButton
            variant="primary"
            size="responsive"
            aria-disabled={attempt || undefined}
            busy={attempt || undefined}
            data-visible-pending={attempt || undefined}
            onPress={() => {
              if (resume.busy || cancelAttempt.current) return;
              const cancel = resume.run();
              if (cancel) {
                cancelAttempt.current = cancel;
                setAttempt(true);
              }
            }}
          >
            {attempt ? 'Resuming…' : 'Resume'}
          </PressButton>
        ) : null}
      </footer>
    </Modal>
  );
}

function ApprovedServices({ scope }: { readonly scope: ApprovedScope }) {
  const { additions, unchanged } = scope.services;
  return (
    <div className={styles.approvalScope}>
      {additions.length > 0 ? (
        <ul className={styles.approvedServices} aria-label="Services approved in this request">
          {additions.map(({ id, label }) => (
            <li key={id}>
              {label}
              {id === 'api-github' && scope.connection ? (
                <span className={styles.connectionLabel}>
                  {scope.connection.label
                    ? `Connection: ${scope.connection.label}`
                    : 'Connection name unavailable'}
                </span>
              ) : null}
            </li>
          ))}
        </ul>
      ) : null}
      {unchanged.length > 0 ? (
        <Disclosure className={styles.approvalDisclosure}>
          <PressButton slot="trigger" placement={styles.disclosureButton}>
            <span className={styles.chevron} aria-hidden="true" />
            Already granted ({unchanged.length})
          </PressButton>
          <DisclosurePanel>
            <ul className={styles.approvedServices} aria-label="Already granted services">
              {unchanged.map(({ id, label }) => (
                <li key={id}>{label}</li>
              ))}
            </ul>
          </DisclosurePanel>
        </Disclosure>
      ) : null}
    </div>
  );
}
