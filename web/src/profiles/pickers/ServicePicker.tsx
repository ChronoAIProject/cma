import { AsyncStatus } from '../../ui/AsyncStatus';
import { focusElement } from '../../ui/focus/focusElement';
import { usePickerServices } from '../../data/profiles/pickers';
import { Presence } from '../../ui/Presence';
import { useId, useRef, useState } from 'react';
import { CatalogFailureNotice } from '../CatalogFailureNotice';
import { catalogFailure } from '../catalogFailure';
import { Input } from '../../ui/Input';
import { IconSearchOutline16 } from '../../ui/icons';
import type { ServiceCatalogClient, ServiceCatalogEntry } from '../client';
import { ReferenceLink } from '../ReferenceLink';
import { isCodexConnection } from '../modelProvider';
import '../Profiles.css';

export function ServicePicker({
  catalog,
  value,
  onChange,
  disabled,
  fixed = [],
  help = 'Choose the services this sandbox needs. We’ll help each user connect any missing services before opening their sandbox.',
}: {
  readonly catalog?: ServiceCatalogClient;
  readonly value: readonly string[];
  readonly onChange: (value: readonly string[]) => void;
  readonly disabled: boolean;
  readonly help?: string;
  readonly fixed?: readonly { readonly id: string; readonly reason: string }[];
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
  const services = usePickerServices(catalog);
  const error = services.error === null ? undefined : catalogFailure(services.error);
  const catalogEntries = error === undefined ? (services.data ?? []) : [];
  const unavailable = catalog === undefined || services.loading || error !== undefined;
  const fixedIds = new Set(fixed.map(({ id }) => id));
  const selectedIds = new Set(value);
  const catalogIds = new Set(catalogEntries.map(({ id }) => id));
  const entries: ServiceCatalogEntry[] = [
    ...fixed.map(({ id, reason }) => ({ id, name: id, description: reason })),
    ...catalogEntries.filter(({ id }) => !fixedIds.has(id)),
    ...value
      .filter((id) => !catalogIds.has(id) && !fixedIds.has(id))
      .map((id) => ({ id, name: 'Service unavailable' })),
  ];
  const visibleEntries = entries.flatMap((entry) => {
    const pinned = fixedIds.has(entry.id);
    if (!pinned && isCodexConnection(entry.id)) return [];
    const selected = selectedIds.has(entry.id);
    const matches = entry.name.toLocaleLowerCase().includes(searchTerm);
    return pinned || selected || matches ? [{ entry, pinned, selected, matches }] : [];
  });
  const matchCount = visibleEntries.filter(({ matches }) => matches).length;
  const resultText =
    catalog === undefined
      ? 'The service catalogue is unavailable.'
      : services.loading
        ? 'Loading services'
        : error
          ? ''
          : searchTerm && matchCount === 0
            ? 'No services match your search.'
            : !searchTerm && visibleEntries.every(({ pinned }) => pinned)
              ? 'No services available'
              : searchTerm
                ? `${matchCount} ${matchCount === 1 ? 'service matches' : 'services match'} your search`
                : `${matchCount} ${matchCount === 1 ? 'service' : 'services'}`;
  return (
    <div className="profile-field">
      <p id={helpId} className="profile-field__help">
        {help}
      </p>
      <label className="sr-only" htmlFor={searchId}>
        Search services
      </label>
      <Input
        ref={searchInput}
        id={searchId}
        value={query}
        icon={<IconSearchOutline16 />}
        aria-describedby={helpId}
        disabled={unavailable}
        readOnly={disabled}
        onChange={(event) => {
          if (!disabled && !unavailable) setQuery(event.target.value);
        }}
      />
      <ul className="profile-service-list" aria-label="Services">
        {visibleEntries.map(({ entry, pinned, selected, matches }) => (
          <li key={entry.id}>
            <label>
              <input
                type="checkbox"
                checked={selected || pinned}
                disabled={disabled || unavailable || pinned}
                onChange={(event) => {
                  if (
                    !event.target.checked &&
                    (!matches || !catalogIds.has(entry.id)) &&
                    event.target === document.activeElement
                  )
                    focusElement(searchInput.current);
                  onChange(
                    event.target.checked
                      ? [...value, entry.id]
                      : value.filter((id) => id !== entry.id),
                  );
                }}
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
      <>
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
        <Presence>
          {catalog === undefined ? null : services.loading ? null : error !== undefined ? (
            <CatalogFailureNotice
              failure={error}
              disabled={disabled}
              onRetry={() => {
                focusElement(document.getElementById(resultId));
                services.retry();
              }}
            />
          ) : null}
        </Presence>
      </>
    </div>
  );
}
