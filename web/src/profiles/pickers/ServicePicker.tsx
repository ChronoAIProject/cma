import { AsyncStatus } from '../../ui/AsyncStatus';
import { focusElement } from '../../ui/focus/focusElement';
import { projectServicePicker, usePickerServices } from '../../data/profiles/pickers';
import { Presence } from '../../ui/Presence';
import { useId, useRef, useState } from 'react';
import { CatalogFailureNotice } from '../CatalogFailureNotice';
import { catalogFailure } from '../catalogFailure';
import { Input } from '../../ui/Input';
import { FieldFrame } from '../../ui/forms/FormField';
import { IconSearchOutline16 } from '../../ui/icons';
import { ReferenceLink } from '../ReferenceLink';
import type { RequestableServiceCatalogClient } from '../client';
import { RequestableServiceFields } from './RequestableServiceFields';
import '../ProfileControls.css';

export function ServicePicker({
  catalog,
  catalogView = 'legacy',
  catalogScope,
  value,
  onChange,
  disabled,
  excluded = [],
  fixed = [],
  granted = [],
  scopeHelp,
  help = 'Choose the services this sandbox needs. We’ll help each user connect any missing services before opening their sandbox.',
}: {
  readonly catalog?: RequestableServiceCatalogClient;
  readonly catalogView?: 'legacy' | 'requestable';
  readonly catalogScope?: string;
  readonly value: readonly string[];
  readonly onChange: (value: readonly string[]) => void;
  readonly disabled: boolean;
  readonly help?: string;
  readonly scopeHelp?: string;
  readonly excluded?: readonly string[];
  readonly fixed?: readonly { readonly id: string; readonly reason: string }[];
  readonly granted?: readonly string[];
}) {
  const searchId = useId();
  const helpId = useId();
  const searchInput = useRef<HTMLInputElement>(null);
  const resultId = useId();
  const [query, setQuery] = useState('');
  const searchTerm = query.trim().toLocaleLowerCase();
  const [lastCatalog, setLastCatalog] = useState(catalog);
  if (lastCatalog !== catalog) {
    setLastCatalog(catalog);
    setQuery('');
  }
  const services = usePickerServices(catalog, catalogView, catalogScope);
  const error = services.error === null ? undefined : catalogFailure(services.error);
  const unavailable = catalog === undefined || services.loading || error !== undefined;
  const { catalogIds, hasSearchableServices, matchCount, visibleEntries } = projectServicePicker({
    entries: services.data?.filter(({ id }) => !excluded.includes(id)) ?? [],
    fixed,
    selected: value,
    search: searchTerm,
    catalog: services.listing,
  });
  function changeSelection(id: string, selected: boolean, trigger: Element) {
    if (!selected && trigger === trigger.ownerDocument.activeElement) {
      const row = visibleEntries.find(({ entry }) => entry.id === id);
      if (!row?.matches || !catalogIds.has(id)) focusElement(searchInput.current);
    }
    onChange(selected ? [...value, id] : value.filter((current) => current !== id));
  }
  let resultText = '';
  const requestable = services.listing !== undefined && services.listing.kind !== 'unsupported';
  if (catalog === undefined) resultText = 'The service catalogue is unavailable.';
  else if (services.loading) resultText = 'Loading services';
  else if (!error) {
    if (!searchTerm)
      resultText = hasSearchableServices ? 'Search to find services.' : 'No services available';
    else if (matchCount === 0) resultText = 'No services match your search.';
    else
      resultText = `${matchCount} ${matchCount === 1 ? 'service matches' : 'services match'} your search${requestable ? '.' : ''}`;
  }
  const failure = (
    <Presence>
      {error === undefined ? null : (
        <CatalogFailureNotice
          failure={error}
          showDiagnostics={!requestable}
          disabled={disabled}
          onRetry={() => {
            focusElement(document.getElementById(resultId));
            services.retry();
          }}
        />
      )}
    </Presence>
  );
  if (requestable) {
    return (
      <RequestableServiceFields
        searchId={searchId}
        searchInput={searchInput}
        query={query}
        onSearch={setQuery}
        resultId={resultId}
        resultText={resultText}
        helpId={helpId}
        scopeHelp={scopeHelp}
        entries={visibleEntries}
        catalogIds={catalogIds}
        granted={granted}
        unavailable={unavailable}
        disabled={disabled}
        failure={failure}
        onSelectionChange={changeSelection}
      />
    );
  }
  return (
    <FieldFrame className="profile-field" id={searchId} label="Search services">
      <Input
        ref={searchInput}
        id={searchId}
        value={query}
        icon={<IconSearchOutline16 />}
        aria-describedby={`${resultId} ${helpId}`}
        disabled={unavailable}
        readOnly={disabled}
        onChange={(event) => {
          if (!disabled && !unavailable) setQuery(event.target.value);
        }}
      />
      <AsyncStatus
        as="p"
        id={resultId}
        live="polite"
        aria-atomic="true"
        tabIndex={-1}
        className={resultText ? 'profile-field__help' : 'sr-only'}
      >
        {resultText}
      </AsyncStatus>
      {scopeHelp ? <p className="profile-field__help">{scopeHelp}</p> : null}
      <p id={helpId} className="profile-field__help">
        {help}
      </p>
      <ul className="profile-service-list" aria-label="Services">
        {visibleEntries.map(({ entry, pinned, selected }) => (
          <li key={entry.id}>
            <label>
              <input
                type="checkbox"
                checked={selected || pinned}
                disabled={disabled || unavailable || pinned}
                onChange={(event) =>
                  changeSelection(entry.id, event.currentTarget.checked, event.currentTarget)
                }
              />
              <span title={[entry.name, entry.description].filter(Boolean).join(' — ')}>
                <ReferenceLink
                  kind="service"
                  id={entry.id}
                  name={entry.name}
                  catalogId={entry.catalogId}
                  detailUrl={entry.detailUrl}
                />{' '}
                {entry.description !== undefined ? <small> {entry.description}</small> : null}
              </span>
            </label>
          </li>
        ))}
      </ul>
      {failure}
    </FieldFrame>
  );
}
