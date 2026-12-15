import type { TriggerDocument } from '@cma/client';
import { Button } from '../ui/Button';
import { InlineConfirm } from '../ui/InlineConfirm';
import {
  IconChevronLeftOutline14,
  IconChevronRightOutline14,
  IconCheckOutline16,
} from '../ui/icons';

export function WizardActions({
  step,
  locked,
  unavailable,
  conflict,
  confirmed,
  revision,
  document,
  retiring,
  pending,
  onBack,
  onSave,
  onRetiring,
  onRetire,
}: {
  readonly step: number;
  readonly locked: boolean;
  readonly unavailable: boolean;
  readonly conflict: boolean;
  readonly confirmed: boolean;
  readonly revision: number;
  readonly document?: TriggerDocument;
  readonly retiring: boolean;
  readonly pending: boolean;
  readonly onBack: () => void;
  readonly onSave: () => void;
  readonly onRetiring: (retiring: boolean) => void;
  readonly onRetire: () => void;
}) {
  return (
    <>
      <footer className="trigger-actions">
        <Button
          variant="outline"
          icon={<IconChevronLeftOutline14 />}
          disabled={locked || step === 0}
          onClick={onBack}
        >
          Back
        </Button>
        <div className="trigger-actions__end">
          <Button variant="outline" disabled={locked || unavailable || conflict} onClick={onSave}>
            Save draft
          </Button>
          {step < 4 ? (
            <Button
              type="submit"
              variant="primary"
              icon={<IconChevronRightOutline14 />}
              disabled={locked || unavailable}
            >
              Next
            </Button>
          ) : (
            <Button
              type="submit"
              variant="primary"
              icon={<IconCheckOutline16 />}
              disabled={locked || unavailable || !confirmed || conflict}
            >
              Publish revision {revision}
            </Button>
          )}
        </div>
      </footer>
      {document?.availability === 'published' ? (
        <div className="trigger-retire">
          {retiring ? (
            <InlineConfirm
              question={`Retire ${document.draft.presentation.title}? New launches will be refused; existing launches remain.`}
              confirmLabel="Retire Trigger"
              busy={locked}
              cancelDisabled={pending}
              onCancel={() => onRetiring(false)}
              onConfirm={onRetire}
            />
          ) : (
            <Button variant="danger" size="sm" disabled={locked} onClick={() => onRetiring(true)}>
              Retire Trigger
            </Button>
          )}
        </div>
      ) : null}
    </>
  );
}
