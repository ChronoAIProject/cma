import { accountGrant } from '../auth/serviceAuthorization';
import { useProfileRead } from '../data/profileReads';
import { signInPath } from '../auth/nyxid';
import { classifyReturnTarget } from '../auth/returnTarget';
import { changeSignIn } from '../state/signIn';
import { Modal } from '../ui/Modal';
import { AsyncStatus } from '../ui/AsyncStatus';

const STATUS = {
  authorized: 'NyxID confirms the account grant is active.',
  partial:
    'The account grant is limited to selected services. Other services may need authorization.',
  expired:
    'The account grant has expired. Authorize required services from your draft to continue.',
  not_granted:
    'No current account grant was found. It may not have been granted or may have been revoked.',
  revoked: 'NyxID confirms the account grant was revoked.',
  unknown: 'The account grant status could not be verified.',
  sign_in_required:
    'Your sign-in is no longer valid. Sign in again with the same account to continue.',
} as const;

export function ServiceAuthorizationDialog({
  owner,
  onClose,
  getReturnFocus,
}: {
  readonly owner: string;
  readonly onClose: () => void;
  readonly getReturnFocus?: () => HTMLElement | null;
}) {
  const destination = classifyReturnTarget(window.location.pathname + window.location.search);
  const query = useProfileRead(owner, accountGrant, ['account-grant'], (signal) =>
    accountGrant(owner, signal),
  );
  const grant =
    query.error === null
      ? query.data
      : { status: 'unknown' as const, managementAccess: undefined, managementUrl: undefined };

  return (
    <Modal open title="Service authorization" onClose={onClose} getReturnFocus={getReturnFocus}>
      <AsyncStatus
        kind={grant === undefined ? 'loading' : 'complete'}
        message={grant === undefined ? 'Checking account grant…' : STATUS[grant.status]}
      />
      {grant?.managementAccess === 'unsupported_credential' && (
        <p>
          NyxID does not allow CMA to read authorization details with this sign-in. Signing in again
          will not change that access.
        </p>
      )}
      {grant !== undefined &&
        grant.status !== 'unknown' &&
        grant.managementAccess !== 'unsupported_credential' && (
          <a
            href={signInPath(destination.kind === 'reject' ? undefined : destination.target)}
            target="_blank"
            rel="noreferrer"
            onClick={() => changeSignIn()}
          >
            Sign in again
          </a>
        )}
      {grant?.managementUrl !== undefined && (
        <a href={grant.managementUrl} target="_blank" rel="noreferrer">
          Manage authorized apps in NyxID
        </a>
      )}
    </Modal>
  );
}
