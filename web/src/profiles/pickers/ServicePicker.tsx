import { AsyncStatus } from '../../ui/AsyncStatus';
import { focusElement } from '../../ui/focus/focusElement';
import { projectServicePicker, usePickerServices } from '../../data/profiles/pickers';
import { Presence } from '../../ui/Presence';
import { useId, useMemo, useRef, useState } from 'react';
import { CatalogFailureNotice } from '../CatalogFailureNotice';
import { catalogFailure } from '../catalogFailure';
import { Input } from '../../ui/Input';
import { Checkbox } from '../../ui/Checkbox';
import { Skeleton } from '../../ui/Skeleton';
import { deletionDisplayName } from '../../deletionDisplayName';
import { FieldFrame } from '../../ui/forms/FormField';
import { IconSearchOutline16 } from '../../ui/icons';
import { ReferenceLink } from '../ReferenceLink';
import styles from './ServicePicker.module.css';
import type { RequestableServiceCatalogClient } from '../client';
import { RequestableServiceFields } from './RequestableServiceFields';

interface PickerProps {
  readonly catalog?: RequestableServiceCatalogClient;
  readonly value: readonly string[];
  readonly onChange: (value: readonly string[]) => void;
  readonly disabled: boolean;
  readonly help?: string;
  readonly scopeHelp?: string;
  readonly excluded?: readonly string[];
  readonly fixed?: readonly { readonly id: string; readonly reason: string }[];
  readonly optionalTools?: boolean;
  readonly granted?: readonly string[];
}

export function ServicePicker({
  catalogView,
  catalogScope,
  ...props
}: PickerProps & {
  readonly catalogView?: 'legacy' | 'requestable';
  readonly catalogScope?: string;
}) {
  const services = usePickerServices(props.catalog, catalogView, catalogScope);
  return <ServicePickerFields {...props} services={services} />;
}

// A dialog that already owns this read can render the picker without another subscription.
export function ServicePickerFields({
  catalog,
  services,
  value,
  onChange,
  disabled,
  excluded = [],
  fixed = [],
  optionalTools = false,
  granted = [],
  scopeHelp,
  help = 'Choose the services this sandbox needs. We’ll help each user connect any missing services before opening their sandbox.',
}: PickerProps & {
  readonly services: ReturnType<typeof usePickerServices>;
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
  const error = useMemo(() => {
    if (services.error === null) return;
    const failure = catalogFailure(services.error);
    if (!optionalTools) return failure;
    const { kind, retry, retryAfterMs } = failure;
    return { kind, retry, retryAfterMs, message: 'Available tools could not be loaded.' };
  }, [services.error, optionalTools]);
  const unavailable = catalog === undefined || services.loading || error !== undefined;
  const catalogEntries = (services.data ?? []).filter(({ id }) => !excluded.includes(id));
  const { catalogIds, hasSearchableServices, matchCount, visibleEntries } = projectServicePicker({
    entries: optionalTools
      ? catalogEntries.map((entry) => ({
          ...entry,
          name: deletionDisplayName(entry.name, '', 'Tool unavailable'),
        }))
      : catalogEntries,
    fixed,
    granted,
    selected: value,
    search: searchTerm,
    catalog: services.listing,
    optionalTools,
  });
  const requestable = optionalTools
    ? services.listing?.kind === 'complete'
    : services.listing !== undefined && services.listing.kind !== 'unsupported';
  function changeSelection(id: string, selected: boolean, trigger?: Element) {
    if (!trigger || trigger === trigger.ownerDocument.activeElement) {
      const row = visibleEntries.find(({ entry }) => entry.id === id);
      const remainsVisible =
        (optionalTools && granted.includes(id)) ||
        (catalogIds.has(id) && (row?.matches || (optionalTools && !requestable && !searchTerm)));
      const returnsToGrantedList =
        requestable && row?.pendingRemoval && !row.matches && catalogIds.has(id);
      if (selected ? returnsToGrantedList : !remainsVisible) focusElement(searchInput.current);
    }
    onChange(selected ? [...value, id] : value.filter((current) => current !== id));
  }
  let resultText = '';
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
          showDiagnostics={!requestable && !optionalTools}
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
    <FieldFrame
      className={styles.servicePickerField}
      id={searchId}
      label={optionalTools ? 'Find a tool' : 'Search services'}
    >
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
        className={styles.help}
      >
        {resultText}
      </AsyncStatus>
      <p id={helpId} className={styles.help}>
        {help}
      </p>
      <ul
        className={
          optionalTools ? `${styles.services} ${styles.optionalServices}` : styles.services
        }
        aria-label="Services"
      >
        {optionalTools && services.loading ? (
          <li aria-hidden="true">
            <Skeleton width="65%" />
          </li>
        ) : null}
        {visibleEntries.map(({ entry, pinned, selected, pendingRemoval }) => (
          <li key={entry.id}>
            {optionalTools ? (
              <Checkbox
                label={entry.name}
                description={pendingRemoval ? 'Pending removal' : undefined}
                checked={selected}
                disabled={disabled || (unavailable && !pendingRemoval)}
                onChange={(checked) => changeSelection(entry.id, checked)}
              />
            ) : (
              <label>
                <input
                  type="checkbox"
                  checked={selected || pinned}
                  disabled={disabled || unavailable || pinned}
                  onChange={({ currentTarget }) =>
                    changeSelection(entry.id, currentTarget.checked, currentTarget)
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
            )}
          </li>
        ))}
      </ul>
      {failure}
    </FieldFrame>
  );
}
