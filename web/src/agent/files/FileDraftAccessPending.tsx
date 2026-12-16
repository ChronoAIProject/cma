import type { ReactNode } from 'react';
import { AsyncStatus } from '../../ui/AsyncStatus';
import { Button } from '../../ui/Button';

export function FileDraftAccessPending({
  navigationPrompt,
  retry,
}: {
  readonly navigationPrompt: ReactNode;
  readonly retry?: () => void;
}) {
  return (
    <>
      {navigationPrompt}
      <AsyncStatus
        kind={retry ? 'error' : 'loading'}
        message={
          retry
            ? 'Files could not be accessed. Try again.'
            : 'Checking file access. Your unsaved changes are kept.'
        }
      />
      {retry && (
        <Button size="sm" onClick={retry}>
          Check access again
        </Button>
      )}
    </>
  );
}
