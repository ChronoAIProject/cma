import type { UseFormSetValue } from 'react-hook-form';
import { Input } from '../ui/Input';
import { Picker } from '../ui/Picker';
import { FormField } from '../ui/forms/FormField';
import { fieldState } from '../ui/forms/fieldBinding';
import type { FormIssue } from '../ui/forms/structuredValidation';
import type { BotCreationDraft } from './BotCreateForm';

export function BotPolicy({
  draft,
  issues,
  setValue,
}: {
  readonly draft: BotCreationDraft;
  readonly issues: readonly FormIssue[];
  readonly setValue: UseFormSetValue<BotCreationDraft>;
}) {
  const state = (name: 'senders' | 'ackSeconds') =>
    fieldState(
      draft[name],
      draft[name] ? issues.find((issue) => issue.path[0] === name)?.message : undefined,
    );
  return (
    <>
      <div className="bots__field">
        <span>Who can talk to this consumer</span>
        <Picker
          label="Admission policy"
          value={draft.admission}
          options={[
            { value: '', label: 'Choose who can talk to this consumer' },
            { value: 'private', label: 'Private chats only' },
            { value: 'allowlist', label: 'Selected senders in private chats' },
            { value: 'mention', label: 'Private chats and groups with a mention' },
          ]}
          onChange={(admission) => setValue('admission', admission)}
        />
        <p>
          Each sender has a separate conversation in each chat. Group replies are visible to the
          group.
        </p>
      </div>
      {draft.admission !== 'allowlist' ? null : (
        <FormField
          className="bots__field"
          label="Sender IDs"
          hint="Separate IDs with commas. Choose at least one sender; duplicates are not allowed."
          state={state('senders')}
          revision={draft.senders}
        >
          {(binding) => (
            <Input
              {...binding}
              value={draft.senders}
              onChange={(event) => setValue('senders', event.target.value)}
            />
          )}
        </FormField>
      )}
      <label className="bots__check">
        <input
          type="checkbox"
          checked={draft.autoFinal}
          onChange={(event) => setValue('autoFinal', event.target.checked)}
        />
        Send the Agent’s final answer automatically
      </label>
      <p>When this is off, the Agent must explicitly send replies using its reply tools.</p>
      <FormField
        className="bots__field"
        label="Acknowledgement delay (seconds)"
        hint="Between 0 and 60 seconds. Zero disables the acknowledgement."
        state={state('ackSeconds')}
        revision={draft.ackSeconds}
      >
        {(binding) => (
          <Input
            {...binding}
            type="number"
            min="0"
            max="60"
            step="0.001"
            value={draft.ackSeconds}
            onChange={(event) => setValue('ackSeconds', event.target.value)}
          />
        )}
      </FormField>
    </>
  );
}
