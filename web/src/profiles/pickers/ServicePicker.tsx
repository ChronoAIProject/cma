import { Presence } from '../../ui/Presence';
import { useEffect, useId, useRef, useState } from 'react';
import { CatalogFailureNotice } from '../CatalogFailureNotice';
import { catalogFailure, type CatalogFailure } from '../catalogFailure';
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
  const resultStatus = useRef<HTMLParagraphElement>(null);
  const [query, setQuery] = useState('');
  const searchTerm = query.trim().toLocaleLowerCase();
  const [reload, setReload] = useState(0);
  const [state, setState] = useState<{
    catalog: ServiceCatalogClient | undefined;
    entries: readonly ServiceCatalogEntry[];
    loading: boolean;
    error?: CatalogFailure;
  }>({ catalog, entries: [], loading: catalog !== undefined });
  if (state.catalog !== catalog) {
    setState({ catalog, entries: [], loading: catalog !== undefined });
    setQuery('');
  }
  const unavailable = catalog === undefined || state.loading || state.error !== undefined;
  useEffect(() => {
    if (catalog === undefined) return;
    const request = new AbortController();
    void catalog
      .listServices({ signal: request.signal })
      .then((entries) => {
        if (!request.signal.aborted) setState({ catalog, entries, loading: false });
      })
      .catch((error: unknown) => {
        if (!request.signal.aborted)
          setState({ catalog, entries: [], loading: false, error: catalogFailure(error) });
      });
    return () => request.abort();
  }, [catalog, reload]);
  const fixedIds = new Set(fixed.map(({ id }) => id));
  const selectedIds = new Set(value);
  const catalogIds = new Set(state.entries.map(({ id }) => id));
  const entries: ServiceCatalogEntry[] = [
    ...fixed.map(({ id, reason }) => ({ id, name: id, description: reason })),
    ...state.entries.filter(({ id }) => !fixedIds.has(id)),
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
      : state.loading
        ? 'Loading services'
        : state.error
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
                    searchInput.current?.focus();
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
        <p
          ref={resultStatus}
          role="status"
          aria-live="polite"
          aria-atomic="true"
          tabIndex={-1}
          className={resultText ? 'profile-field__help' : 'sr-only'}
        >
          {resultText}
        </p>
        <Presence>
          {catalog === undefined ? null : state.loading ? null : state.error !== undefined ? (
            <CatalogFailureNotice
              failure={state.error}
              disabled={disabled}
              onRetry={() => {
                resultStatus.current?.focus();
                setState({ catalog, entries: [], loading: true });
                setReload((version) => version + 1);
              }}
            />
          ) : null}
        </Presence>
      </>
    </div>
  );
}
