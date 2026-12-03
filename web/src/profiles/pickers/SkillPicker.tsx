import { AsyncStatus } from '../../ui/AsyncStatus';
import { useKnownChoices, usePickerSkills } from '../../data/profiles/pickers';
import { Presence } from '../../ui/Presence';
import { useState } from 'react';
import { Button } from '../../ui/Button';
import { Input } from '../../ui/Input';
import { Picker } from '../../ui/Picker';
import { IconPlusOutline16, IconSearchOutline16, IconTrashOutline16 } from '../../ui/icons';
import type { SkillCatalogClient, SkillReference } from '../client';
import { isSkillVersion } from '../validation';
import { ReferenceLink } from '../ReferenceLink';

export function SkillPicker({
  catalog,
  value,
  onChange,
  disabled,
  error,
}: {
  readonly catalog?: SkillCatalogClient;
  readonly value: readonly SkillReference[];
  readonly onChange: (skills: readonly SkillReference[]) => void;
  readonly disabled: boolean;
  readonly error?: string;
}) {
  const [query, setQuery] = useState('');
  const state = usePickerSkills(catalog, query);
  const known = useKnownChoices(state.items, catalog);
  return (
    <div className="skill-picker">
      <label className="sr-only" htmlFor="profile-skill-search">
        Search Ornn skills
      </label>
      <Input
        id="profile-skill-search"
        placement="skill-picker__search"
        aria-describedby={`profile-skill-search-help${error === undefined ? '' : ' profile-skills-error'}`}
        aria-invalid={error === undefined ? undefined : true}
        icon={<IconSearchOutline16 />}
        placeholder="Search Ornn skills"
        value={query}
        disabled={disabled || catalog === undefined}
        onChange={(event) => {
          setQuery(event.target.value);
        }}
      />
      <p id="profile-skill-search-help" className="profile-field__help">
        Search Ornn, then choose the skills and versions this agent should use.
      </p>
      <Presence>
        {catalog === undefined ? (
          <AsyncStatus as="p" live="polite">
            The skill catalogue is unavailable.
          </AsyncStatus>
        ) : null}
      </Presence>
      {value.length === 0 ? (
        <p className="profile-field__help">No skills selected.</p>
      ) : (
        <ul className="skill-picker__selected">
          {value.map((skill, index) => {
            const entry = known?.get(skill.id);
            const versions = entry?.versions.filter(isSkillVersion) ?? [];
            return (
              <li key={`${skill.id}:${String(index)}`}>
                <span>
                  <ReferenceLink
                    kind="skill"
                    id={skill.id}
                    name={entry?.name}
                    version={skill.version}
                  />
                </span>
                <div>
                  <label className="sr-only" htmlFor={`profile-skill-version-${String(index)}`}>
                    Version for {entry?.name ?? 'selected skill'}
                  </label>
                  <Picker
                    id={`profile-skill-version-${String(index)}`}
                    label={`Version for ${entry?.name ?? 'selected skill'}`}
                    describedBy={`profile-skill-version-${String(index)}-help`}
                    placement="skill-picker__version"
                    value={skill.version ?? ''}
                    options={[
                      ...(skill.version !== undefined && versions.includes(skill.version)
                        ? []
                        : [
                            {
                              value: skill.version ?? '',
                              label: skill.version ?? 'Choose release',
                              unavailable: 'This release is not in the current catalogue.',
                            },
                          ]),
                      ...versions.map((version) => ({ value: version, label: version })),
                    ]}
                    disabled={disabled || versions.length === 0}
                    onChange={(version) =>
                      onChange(
                        value.map((current, at) =>
                          at === index ? { ...current, version } : current,
                        ),
                      )
                    }
                  />
                  <Button
                    size="sm"
                    icon={<IconTrashOutline16 />}
                    aria-label={`Remove ${entry?.name ?? 'selected skill'}`}
                    title={`Remove ${entry?.name ?? 'selected skill'}`}
                    disabled={disabled}
                    onClick={() => onChange(value.filter((_, at) => at !== index))}
                  />
                </div>
                <p
                  id={`profile-skill-version-${String(index)}-help`}
                  className="profile-field__help skill-picker__version-help"
                >
                  {versions.length === 0
                    ? 'Release versions are unavailable. The selected pin is unchanged.'
                    : skill.version !== undefined && versions.includes(skill.version)
                      ? 'Pinned to a published Ornn release.'
                      : 'Choose a published Ornn release.'}
                </p>
              </li>
            );
          })}
        </ul>
      )}
      <ul className="skill-picker__results" aria-label="Ornn skills" aria-busy={state.loading}>
        {state.items.map((entry) => {
          const selected = value.some((skill) => skill.id === entry.id);
          const version = entry.versions.find(isSkillVersion);
          return (
            <li key={entry.id}>
              <div>
                <strong>
                  <ReferenceLink kind="skill" id={entry.id} name={entry.name} />
                </strong>
                {entry.description === undefined ? null : <p>{entry.description}</p>}
                <span>{entry.versions[0] === undefined ? '' : `Version ${entry.versions[0]}`}</span>
              </div>
              <Button
                size="sm"
                icon={<IconPlusOutline16 />}
                aria-label={`Add ${entry.name}`}
                title={
                  selected
                    ? 'Already selected'
                    : value.length >= 32
                      ? 'At most 32 skills'
                      : `Add ${entry.name}`
                }
                disabled={disabled || selected || value.length >= 32 || version === undefined}
                onClick={() => onChange([...value, { source: 'ornn', id: entry.id, version }])}
              />
              {version === undefined ? <span>No published releases</span> : null}
            </li>
          );
        })}
      </ul>
      {state.loading ? <AsyncStatus kind="loading" message="Loading skills" /> : null}
      <>
        {state.error !== null ? null : catalog !== undefined &&
          !state.loading &&
          state.items.length === 0 ? (
          <p>No matching skills</p>
        ) : null}
        <Presence>
          {state.error !== null ? (
            <div role="alert">
              <p>Skills could not be loaded.</p>
              <Button size="sm" onClick={state.retry}>
                Try again
              </Button>
            </div>
          ) : null}
        </Presence>
      </>
      {!state.next ? null : (
        <Button size="sm" disabled={state.loading} onClick={state.more}>
          More skills
        </Button>
      )}
    </div>
  );
}
