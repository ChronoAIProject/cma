import { buttonClassName } from './Button';
import { useEffect, useRef, useState } from 'react';
import { createRequestCancellation } from '@cma/client';
import { AsyncStatus } from './AsyncStatus';
import { ComboBox } from './ComboBox';
import './Input.css';
import { Button } from './Button';
import './ShareRecipientSearch.css';

type Identity = { readonly subject: string; readonly display_name: string | null };
type SearchReply<Person> = { readonly text: string; readonly people?: readonly Person[] };
const name = (person: Identity) => person.display_name?.trim() || 'Name unavailable';

export function ShareRecipientSearch<Person extends Identity>({
  search,
  value,
  onChange,
  disabled,
  single = false,
}: {
  readonly search: (query: string, signal: AbortSignal) => Promise<readonly Person[]>;
  readonly value: readonly Person[];
  readonly onChange: (value: readonly Person[]) => void;
  readonly disabled: boolean;
  readonly single?: boolean;
}) {
  const [query, setQuery] = useState('');
  const [dismissed, setDismissed] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  const selectedList = useRef<HTMLUListElement>(null);
  const [reply, setReply] = useState<SearchReply<Person>>();
  const text = query.trim();
  const length = new TextEncoder().encode(text).length;
  const searchable = single ? length >= 1 && length <= 255 : length >= 2 && length <= 128;
  const current = reply?.text === text ? reply : undefined;
  const results = current?.people ?? [];
  const loading = searchable && !current;
  const error = current && !current.people;
  const empty = searchable && current?.people?.length === 0;
  const status = loading ? 'Finding people…' : empty ? 'No matching people.' : '';
  useEffect(() => {
    if (!searchable) return;
    const request = createRequestCancellation();
    const timer = setTimeout(() => {
      void search(text, request.signal).then(
        (people) => {
          if (!request.signal.aborted) setReply({ text, people });
        },
        () => {
          if (!request.signal.aborted) setReply({ text });
        },
      );
    }, 250);
    return () => {
      request.abort();
      clearTimeout(timer);
    };
  }, [search, searchable, text]);
  const identity = (person: Person, fallback = 'Name unavailable') => (
    <span className={single ? 'share-recipient-search__identity' : undefined}>
      {person.display_name?.trim() || fallback}
      {single ? <small>{person.subject}</small> : null}
    </span>
  );
  const options =
    !single || !value.length
      ? results.map((person) => {
          const selected = value.some((entry) => entry.subject === person.subject);
          return {
            id: person.subject,
            text: [
              name(person),
              single ? person.subject : null,
              single ? 'Select' : selected ? 'Added' : 'Add',
            ]
              .filter(Boolean)
              .join(' '),
            content: (focused: boolean) => (
              <>
                {identity(person)}
                <div
                  aria-disabled={selected || undefined}
                  className={buttonClassName('ghost', 'sm')}
                  style={
                    focused ? { background: 'var(--dsw-alias-interactive-bg-hover)' } : undefined
                  }
                >
                  {single ? 'Select' : selected ? 'Added' : 'Add'}
                </div>
              </>
            ),
            disabled: selected,
          };
        })
      : [];
  return (
    <ComboBox
      label="Find share recipients"
      listLabel="Matching people"
      className="share-recipient-search"
      inputClassName="input__control"
      inputRef={inputRef}
      query={query}
      disabled={disabled}
      maxLength={single ? 255 : 128}
      open={
        !dismissed && searchable && (!single || !value.length) && (loading || results.length > 0)
      }
      onDismiss={() => setDismissed(true)}
      onQueryChange={(next) => {
        if (single && value.length) onChange([]);
        setQuery(next);
        setDismissed(false);
        if (next.trim() !== text) setReply(undefined);
      }}
      options={options}
      onChoose={(id) => {
        const person = results.find((entry) => entry.subject === id);
        if (person && !value.some((entry) => entry.subject === id)) {
          onChange(single ? [person] : [...value, person]);
        }
      }}
      listClassName="share-recipient-search__list"
      field={(input) => (
        <label>
          <span>{single ? 'Find people by name or NyxID user ID' : 'Find people by username'}</span>
          <span className="input">{input}</span>
        </label>
      )}
      beforeOptions={
        <>
          {value.length ? (
            <ul
              ref={selectedList}
              className="share-recipient-search__list"
              aria-label="Selected recipients"
            >
              {value.map((person, index) => (
                <li key={person.subject}>
                  {identity(person, single ? undefined : 'Selected person')}
                  <Button
                    variant="danger"
                    size="sm"
                    disabled={disabled}
                    aria-label={`Remove ${person.display_name?.trim() || 'person'}`}
                    onClick={(event) => {
                      if (document.activeElement === event.currentTarget) {
                        const buttons = selectedList.current?.querySelectorAll('button');
                        (buttons?.[index + 1] ?? buttons?.[index - 1] ?? inputRef.current)?.focus();
                      }
                      onChange(value.filter((item) => item.subject !== person.subject));
                    }}
                  >
                    Remove
                  </Button>
                </li>
              ))}
            </ul>
          ) : null}
          <AsyncStatus
            as="p"
            live="polite"
            aria-atomic="true"
            className={status ? undefined : 'sr-only'}
          >
            {status}
          </AsyncStatus>
          {error ? (
            <p role="alert">People could not be loaded. Adjust the search to retry.</p>
          ) : null}
        </>
      }
    />
  );
}
