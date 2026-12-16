import { Button } from '../ui/Button';
import { InlineConfirm } from '../ui/InlineConfirm';
import { Presence } from '../ui/Presence';
import type { PublisherFailure } from '../state/publisherCommands';

export function WizardFailure({
  failure,
  placementConflict,
  conflict,
  reloadConfirm,
  locked,
  pending,
  onRetry,
  onReload,
  onReloadConfirm,
}: {
  readonly failure?: PublisherFailure;
  readonly placementConflict: boolean;
  readonly conflict: boolean;
  readonly reloadConfirm: boolean;
  readonly locked: boolean;
  readonly pending: boolean;
  readonly onRetry: () => void;
  readonly onReload: () => void;
  readonly onReloadConfirm: (confirm: boolean) => void;
}) {
  return (
    <Presence>
      {failure === undefined && !placementConflict ? null : (
        <div className="trigger-failure" role="alert">
          <p id="trigger-command-error">
            {failure?.message ?? 'The saved draft changed. Your changes are still here.'}
          </p>
          {failure?.uncertain ? (
            <div className="trigger-inline-actions">
              <Button variant="outline" size="sm" disabled={pending} onClick={onRetry}>
                Retry original request
              </Button>
            </div>
          ) : null}
          {conflict ? (
            reloadConfirm ? (
              <InlineConfirm
                question="Replace your unsaved changes with the current saved draft?"
                confirmLabel="Load current draft"
                busy={locked}
                onConfirm={onReload}
                onCancel={() => onReloadConfirm(false)}
              />
            ) : (
              <div className="trigger-inline-actions">
                <Button
                  variant="outline"
                  size="sm"
                  disabled={locked}
                  onClick={() => onReloadConfirm(true)}
                >
                  Load current draft
                </Button>
              </div>
            )
          ) : null}
        </div>
      )}
    </Presence>
  );
}
