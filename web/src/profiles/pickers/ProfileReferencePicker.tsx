import { AsyncStatus } from '../../ui/AsyncStatus';
import { useKnownChoices, usePickerProfiles } from '../../data/profiles/pickers';
import { Presence } from '../../ui/Presence';
import { useId, useState } from 'react';
import type { ProfileReference } from '../../api/types';
import { Button } from '../../ui/Button';
import { Input } from '../../ui/Input';
import { IconPlusOutline16, IconSearchOutline16 } from '../../ui/icons';
import type { ProfilesClient } from '../client';
import type { MarketplaceClient } from '../marketplace/client';
import { ChoiceGroup } from '../ChoiceGroup';
import { moveItem, OrderedActions } from './OrderedActions';
import { ReferenceLink } from '../ReferenceLink';

export function ProfileReferencePicker({
  kind,
  profiles,
  marketplace,
  value,
  onChange,
  maximum,
  disabled,
  error,
}: {
  readonly kind: 'agent' | 'workspace';
  readonly profiles: ProfilesClient;
  readonly marketplace: Pick<MarketplaceClient, 'listMarketplace'>;
  readonly value: readonly ProfileReference[];
  readonly onChange: (value: readonly ProfileReference[]) => void;
  readonly maximum: number;
  readonly disabled: boolean;
  readonly error?: string;
}) {
  const id = useId();
  const [source, setSource] = useState<'own' | 'public'>('own');
  const [query, setQuery] = useState('');
  const state = usePickerProfiles(profiles, marketplace, kind, source, query);
  const names = useKnownChoices(state.items, profiles, marketplace);
  const entries = state.items.filter(
    (entry) =>
      source === 'public' || entry.name.toLocaleLowerCase().includes(query.toLocaleLowerCase()),
  );
  return (
    <div className="profile-field">
      <p id={`${id}-help`} className="profile-field__help">
        Choose up to {maximum} published {kind} profiles; they start in the order shown.
      </p>
      <ol className="profile-ordered-list">
        {value.map((entry, index) => (
          <li key={`${entry.id}:${String(entry.revision)}:${String(index)}`}>
            <span>
              <ReferenceLink kind={kind} id={entry.id} name={names?.get(entry.id)?.name} /> ·
              Revision {entry.revision}
            </span>
            <OrderedActions
              label={`${kind} profile ${String(index + 1)}`}
              index={index}
              length={value.length}
              disabled={disabled}
              onMove={(to) => onChange(moveItem(value, index, to))}
              onRemove={() => onChange(value.filter((_, at) => at !== index))}
            />
          </li>
        ))}
      </ol>
      <ChoiceGroup
        label={`${kind === 'agent' ? 'Agent' : 'Workspace'} profile source`}
        options={[
          { value: 'own', label: 'My profiles' },
          { value: 'public', label: 'Public profiles' },
        ]}
        value={source}
        disabled={disabled}
        onChange={(next) => {
          setSource(next);
        }}
      />
      <label className="sr-only" htmlFor={id}>
        Search {kind} profiles
      </label>
      <Input
        id={id}
        icon={<IconSearchOutline16 />}
        value={query}
        aria-describedby={`${id}-help`}
        disabled={disabled}
        onChange={(event) => {
          setQuery(event.target.value);
        }}
      />
      <ul
        className="profile-picker-results"
        aria-label={`Available ${kind} profiles`}
        aria-busy={state.loading}
      >
        {entries.map((entry) => (
          <li key={entry.id}>
            <span>
              <ReferenceLink kind={kind} id={entry.id} name={entry.name} /> · Revision{' '}
              {entry.revision}
            </span>
            <Button
              type="button"
              size="sm"
              icon={<IconPlusOutline16 />}
              title={`Add ${entry.name}`}
              aria-label={`Add ${entry.name}`}
              disabled={
                disabled ||
                value.length >= maximum ||
                value.some(
                  (selected) => selected.id === entry.id && selected.revision === entry.revision,
                )
              }
              onClick={() => onChange([...value, { id: entry.id, revision: entry.revision }])}
            />
          </li>
        ))}
      </ul>
      {state.loading ? <AsyncStatus kind="loading" message="Loading profiles" /> : null}
      <>
        {state.error === null ? (
          !state.loading && entries.length === 0 ? (
            <p>No matching published profiles</p>
          ) : null
        ) : null}
        <Presence>
          {state.error === null ? null : (
            <div role="alert">
              <p>Profiles could not be loaded.</p>
              <Button type="button" onClick={state.retry}>
                Try again
              </Button>
            </div>
          )}
        </Presence>
      </>
      {!state.next ? null : (
        <Button type="button" disabled={state.loading} onClick={state.more}>
          More profiles
        </Button>
      )}
      {error === undefined ? null : <p className="profile-field__error">{error}</p>}
    </div>
  );
}
