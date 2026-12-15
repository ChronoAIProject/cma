import { Picker } from '../ui/Picker';
import { Presence } from '../ui/Presence';
import { FormField } from '../ui/forms/FormField';
import { fieldState } from '../ui/forms/fieldBinding';
import { useState } from 'react';
import { usePublisherPages } from '../data/publisherReads';
import type { ProfileKind, ProfileReference } from '@cma/client';
import { Alert } from '../ui/Alert';
import { Button } from '../ui/Button';
import { IconRefreshOutline16 } from '../ui/icons';
import type { PublisherProfile, PublisherProfileChoice, TriggerPublisherClient } from './client';
import { profileSummary } from './model';
import { ReferenceLink } from '../profiles/ReferenceLink';

export function ProfilePicker({
  client,
  kind,
  value,
  references = [],
  error,
  disabled,
  onSelect,
}: {
  readonly client: TriggerPublisherClient;
  readonly kind: ProfileKind;
  readonly value?: PublisherProfile;
  readonly references?: readonly ProfileReference[];
  readonly error?: string;
  readonly disabled: boolean;
  readonly onSelect: (choice: PublisherProfileChoice) => void;
}) {
  const [source, setSource] = useState<'own' | 'public' | 'sandbox'>(
    kind === 'workspace' && references.length > 0 ? 'sandbox' : 'own',
  );
  const [reload, setReload] = useState(0);
  const selectedSource = source === 'sandbox' && references.length === 0 ? 'own' : source;
  const profilePages = usePublisherPages(
    client,
    ['profile-choices', kind, selectedSource, JSON.stringify(references), reload],
    async (cursor, signal) => {
      if (selectedSource !== 'sandbox')
        return client.listProfiles(kind, selectedSource, { cursor, signal });
      return {
        items: await Promise.all(
          references.map((reference) => client.readProfile(kind, reference, { signal })),
        ),
      };
    },
    (item) => JSON.stringify([item.id, item.revision]),
  );
  const { items: choices, loading } = profilePages;
  const failure = profilePages.failedMore
    ? 'More profile choices could not be loaded.'
    : profilePages.failed
      ? 'Profile choices could not be loaded.'
      : undefined;
  const id = `publisher-${kind}`;
  const current = value === undefined ? '' : `${value.id}:${String(value.revision)}`;
  return (
    <FormField
      id={id}
      label={`${kind} profile`}
      className="trigger-field"
      hint={value === undefined ? 'No revision selected' : profileSummary(value)}
      hintSuffix="summary"
      hintClassName="trigger-caption"
      errorClassName="trigger-error"
      announceError
      revision={current}
      state={fieldState(current, error)}
      footer={
        <>
          <Presence>
            {failure === undefined ? null : (
              <Alert
                tone="error"
                actions={
                  <Button
                    variant="outline"
                    size="sm"
                    icon={<IconRefreshOutline16 />}
                    disabled={disabled || loading}
                    onClick={() => setReload((current) => current + 1)}
                  >
                    Try again
                  </Button>
                }
              >
                {failure}
              </Alert>
            )}
          </Presence>
          {!profilePages.hasMore ? null : (
            <div className="trigger-inline-actions">
              <Button
                variant="outline"
                size="sm"
                disabled={disabled || loading}
                onClick={() => void profilePages.more()}
              >
                Load more
              </Button>
            </div>
          )}
        </>
      }
    >
      {(binding) => (
        <>
          <div className="trigger-picker__controls">
            <Picker
              label={`${kind} profile source`}
              value={selectedSource}
              disabled={disabled}
              onChange={(choice) => setSource(choice as typeof source)}
              options={[
                ...(kind === 'workspace' && references.length > 0
                  ? [{ value: 'sandbox', label: 'From Sandbox profile' }]
                  : []),
                { value: 'own', label: 'My profiles' },
                { value: 'public', label: 'Public profiles' },
              ]}
            />
            <Picker
              field={binding}
              value={current}
              disabled={disabled || loading}
              onChange={(choice) => {
                const chosen = choices.find(
                  (item) => `${item.id}:${String(item.revision)}` === choice,
                );
                if (chosen !== undefined) onSelect(chosen);
              }}
              label={`${kind} profile`}
              options={[
                {
                  value: '',
                  label: loading ? 'Loading profiles' : 'Choose a published revision',
                  unavailable: 'Choose a published revision below.',
                },
                ...(value !== undefined &&
                !choices.some((item) => item.id === value.id && item.revision === value.revision)
                  ? [
                      {
                        value: current,
                        label: `${value.name} / Revision ${value.revision}`,
                        unavailable: 'This revision is not in the current catalog.',
                      },
                    ]
                  : []),
                ...choices.map((choice) => ({
                  value: `${choice.id}:${String(choice.revision)}`,
                  label: `${choice.name} / Revision ${choice.revision}${choice.public ? '' : ' / Private'}`,
                })),
              ]}
            />
          </div>
          {value === undefined ? null : (
            <p>
              <ReferenceLink kind={kind} id={value.id} name={value.name} />
            </p>
          )}
        </>
      )}
    </FormField>
  );
}
