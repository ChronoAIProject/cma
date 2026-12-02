import { useRef, useState } from 'react';
import { Button } from '../ui/Button';
import { Alert } from '../ui/Alert';
import { ShareRecipientSearch } from '../ui/ShareRecipientSearch';
import { ActionButton } from '../ui/actions/ActionButton';
import { useAsyncAction } from '../ui/actions/useAsyncAction';
import type { ActionOutcome } from '../ui/actions/types';
import { Sample } from './example';

export function ActionExamples() {
  const complete = useRef<(outcome: ActionOutcome) => void>(null);
  const action = useAsyncAction({
    execute: () =>
      new Promise((resolve) => {
        complete.current = resolve;
      }),
    availability: { allowed: true },
    pendingLabel: 'Saving sample…',
    unknownMessage: 'Sample result unknown',
    reportUnexpectedError: (error) => console.error(error),
  });
  const disabled = useAsyncAction({
    execute: () => Promise.resolve({ kind: 'succeeded', message: 'Saved' }),
    availability: { allowed: false, reasonId: 'catalogue-action-reason' },
    pendingLabel: 'Saving sample…',
    unknownMessage: 'Sample result unknown',
    reportUnexpectedError: (error) => console.error(error),
  });

  function settle(outcome: ActionOutcome) {
    complete.current?.(outcome);
    complete.current = null;
  }

  return (
    <>
      <Sample state="Ready, loading, success, and error">
        <ActionButton action={action} variant="primary">
          {action.busy ? 'Saving…' : 'Start save'}
        </ActionButton>
        <Button
          disabled={!action.busy}
          onClick={() => settle({ kind: 'succeeded', message: 'Sample saved' })}
        >
          Resolve
        </Button>
        <Button
          disabled={!action.busy}
          onClick={() => settle({ kind: 'rejected', message: 'Could not save sample' })}
        >
          Reject
        </Button>
        {action.state.phase === 'settled' && (
          <Alert
            tone={action.state.outcome.kind === 'succeeded' ? 'success' : 'error'}
            title={action.state.outcome.message}
          />
        )}
      </Sample>
      <Sample state="Unavailable">
        <ActionButton action={disabled}>Save locked item</ActionButton>
        <p id="catalogue-action-reason">The sample item is locked.</p>
      </Sample>
    </>
  );
}

const person = { subject: 'sample-reviewer', display_name: 'Sample Reviewer' };
const search = (query: string): Promise<readonly (typeof person)[]> => {
  if (query === 'pending') {
    // A pending fixture stays stable for screenshots until the query changes.
    return new Promise(() => undefined);
  }
  if (query === 'failed') return Promise.reject(new Error('Simulated search failure'));
  return Promise.resolve(query === 'sample' ? [person] : []);
};

export function RecipientExamples() {
  const [people, setPeople] = useState<readonly (typeof person)[]>([]);
  return (
    <>
      <Sample state="Default, results, empty, loading, and error">
        <ShareRecipientSearch
          search={search}
          value={people}
          onChange={setPeople}
          disabled={false}
        />
        <p>
          Search for <code>sample</code>, <code>pending</code>, or <code>failed</code>.
        </p>
      </Sample>
      <Sample state="Disabled with a selected recipient">
        <ShareRecipientSearch
          search={search}
          value={[person]}
          onChange={setPeople}
          disabled
          single
        />
      </Sample>
    </>
  );
}
