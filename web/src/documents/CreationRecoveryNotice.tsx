import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { CreationRequestHelp } from './CreationRequestHelp';
import type { CreationRecovery } from './creationRecovery';
import { DocumentLimitNotice } from './DocumentLimitNotice';
import { documentWriteRefused } from './documentLimits';
import { downloadDocumentFile } from './documentDownload';

export function CreationRecoveryNotice({
  recovery,
  createError,
  onEdit,
}: {
  readonly recovery: CreationRecovery;
  readonly createError?: string;
  readonly onEdit?: () => void;
}) {
  const intent = recovery.request;
  const refused = documentWriteRefused(recovery.status);
  return (
    <>
      {recovery.unsent ? (
        <Alert tone={createError ? 'error' : 'info'}>
          {createError ?? 'This request hasn’t been sent.'}
        </Alert>
      ) : recovery.limit ? (
        <DocumentLimitNotice
          creating
          limit={recovery.limit}
          reasons={recovery.limitReasons}
          onDownload={() =>
            downloadDocumentFile({
              blob: new Blob([intent.title], { type: 'text/plain;charset=utf-8' }),
              filename: 'document-title.txt',
            })
          }
        >
          {createError ? <p>{createError}</p> : null}
          <p>Retry uses the same creation request.</p>
          {recovery.uncertain ? <p>The original creation is still unconfirmed.</p> : null}
        </DocumentLimitNotice>
      ) : (
        <Alert tone="error" title={refused ? 'Creation request refused' : 'Creation not confirmed'}>
          {createError ? <p>{createError}</p> : null}
          {refused ? (
            <p>This attempt was refused (HTTP {recovery.status}). Retry uses the same request.</p>
          ) : (
            <p>Creation has not been confirmed. Retry uses the same request.</p>
          )}
          {refused && recovery.uncertain ? (
            <p>The original creation is still unconfirmed.</p>
          ) : null}
        </Alert>
      )}
      <p>You can return to Artifacts in this browser tab to resume this request.</p>
      {refused && !recovery.uncertain && onEdit ? (
        <div className="document-creation-fields__actions">
          <Button variant="outline" size="sm" onClick={onEdit}>
            Edit as a new request
          </Button>
        </div>
      ) : null}
      <CreationRequestHelp request={intent} status={recovery.status} refused={refused} />
    </>
  );
}
