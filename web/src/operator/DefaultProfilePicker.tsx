import { Picker } from '../ui/Picker';
import { useId, useState } from 'react';
import type { ProfileKind, ProfileReference } from '@cma/client';
import { Button } from '../ui/Button';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Input } from '../ui/Input';
import { IconRefreshOutline16, IconSearchOutline16 } from '../ui/icons';
import type { OperatorClient } from './client';
import { useDefaultProfiles } from '../data/operator';
import { FailureNotice } from './records';
import { ReferenceLink } from '../profiles/ReferenceLink';

export function DefaultProfilePicker({
  client,
  kind,
  value,
  disabled,
  error,
  onChange,
}: {
  readonly client: OperatorClient;
  readonly kind: ProfileKind;
  readonly value: ProfileReference;
  readonly disabled: boolean;
  readonly error?: string;
  readonly onChange: (value: ProfileReference) => void;
}) {
  const errorId = useId();
  const [search, setSearch] = useState('');
  const [query, setQuery] = useState('');
  const state = useDefaultProfiles(client, kind, query);
  const selected = `${value.id}:${value.revision}`;
  const containsSelected = state.items.some(
    (item) => `${item.id}:${item.latest_revision}` === selected,
  );
  return (
    <div className="operator-default-picker">
      <label className="operator-field">
        <span>
          {kind[0]?.toUpperCase()}
          {kind.slice(1)} profile
        </span>
        <Picker
          label={`Default ${kind} profile`}
          value={selected}
          disabled={disabled}
          invalid={error !== undefined}
          describedBy={error === undefined ? undefined : errorId}
          onChange={(choice) => {
            const option = state.items.find(
              (item) => `${item.id}:${item.latest_revision}` === choice,
            );
            if (option !== undefined) onChange({ id: option.id, revision: option.latest_revision });
          }}
          options={[
            ...(containsSelected
              ? []
              : [
                  {
                    value: selected,
                    label: `Current profile / revision ${value.revision}`,
                    unavailable: 'This revision is not in the current catalog.',
                  },
                ]),
            ...state.items.map((item) => ({
              value: `${item.id}:${item.latest_revision}`,
              label: `${item.name} / revision ${item.latest_revision} / ${item.owner_display}`,
            })),
          ]}
        />
      </label>
      <p>
        <ReferenceLink
          kind={kind}
          id={value.id}
          name={state.items.find((item) => item.id === value.id)?.name}
        />
      </p>
      {error === undefined ? null : (
        <p className="operator-failure" id={errorId}>
          {error}
        </p>
      )}
      <div className="operator-actions">
        <Input
          aria-label={`Search public ${kind} profiles`}
          value={search}
          disabled={disabled}
          maxLength={255}
          onChange={(event) => setSearch(event.target.value)}
        />
        <Button
          size="sm"
          disabled={disabled || state.loading}
          aria-label={`Search ${kind} profiles`}
          title={`Search ${kind} profiles`}
          icon={<IconSearchOutline16 />}
          onClick={() => {
            if (search === query) state.refresh();
            else setQuery(search);
          }}
        />
        <Button
          size="sm"
          disabled={disabled || state.loading}
          aria-label={`Refresh ${kind} profiles`}
          title={`Refresh ${kind} profiles`}
          icon={<IconRefreshOutline16 />}
          onClick={state.refresh}
        />
        {!state.next ? null : (
          <Button size="sm" disabled={disabled || state.loading} onClick={state.more}>
            More profiles
          </Button>
        )}
      </div>
      {state.loading ? (
        <AsyncStatus as="p" live="polite">
          Loading public {kind} profiles
        </AsyncStatus>
      ) : null}
      <FailureNotice failure={state.error} />
    </div>
  );
}
