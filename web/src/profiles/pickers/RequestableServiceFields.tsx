import type { ReactNode, RefObject } from 'react';
import { Button } from 'react-aria-components/Button';
import { Input } from 'react-aria-components/Input';
import { AsyncStatus } from '../../ui/AsyncStatus';
import { buttonClassName } from '../../ui/Button';
import { focusElement } from '../../ui/focus/focusElement';
import { FieldFrame } from '../../ui/forms/FormField';
import { Presence } from '../../ui/Presence';
import type { projectServicePicker } from '../../data/profiles/pickers';
import styles from './RequestableServiceFields.module.css';

export function RequestableServiceFields({
  searchId,
  searchInput,
  query,
  onSearch,
  resultId,
  resultText,
  helpId,
  scopeHelp,
  entries,
  granted,
  unavailable,
  disabled,
  failure,
  onSelect,
  onRemove,
}: {
  readonly searchId: string;
  readonly searchInput: RefObject<HTMLInputElement | null>;
  readonly query: string;
  readonly onSearch: (query: string) => void;
  readonly resultId: string;
  readonly resultText: string;
  readonly helpId: string;
  readonly scopeHelp?: string;
  readonly entries: ReturnType<typeof projectServicePicker>['visibleEntries'];
  readonly granted: readonly string[];
  readonly unavailable: boolean;
  readonly disabled: boolean;
  readonly failure: ReactNode;
  readonly onSelect: (id: string) => void;
  readonly onRemove: (id: string) => void;
}) {
  const fixed = entries.filter(({ pinned }) => pinned);
  return (
    <div className={styles.fields}>
      <FieldFrame className={styles.searchField} id={searchId} label="Search services">
        <Input
          className={styles.searchInput}
          ref={searchInput}
          id={searchId}
          type="search"
          value={query}
          aria-describedby={scopeHelp ? `${resultId} ${helpId}` : resultId}
          disabled={unavailable}
          readOnly={disabled}
          onChange={(event) => onSearch(event.target.value)}
        />
      </FieldFrame>
      <div className={styles.results}>
        <AsyncStatus
          as="p"
          id={resultId}
          live="polite"
          aria-atomic="true"
          tabIndex={-1}
          className={styles.meta}
        >
          {resultText}
        </AsyncStatus>
        {entries
          .filter(({ pinned }) => !pinned)
          .map(({ entry, selected, matches }) => {
            const name = entry.name;
            const status = granted.includes(entry.id)
              ? 'Already granted'
              : selected
                ? 'Selected for review · Connection required'
                : 'Connection required';
            const action = selected ? 'Remove' : 'Select';
            return (
              <div key={entry.id} className={styles.serviceRow}>
                <div>
                  <strong>{name}</strong>
                  <p className={styles.meta}>{status}</p>
                </div>
                <Button
                  className={buttonClassName('outline', 'md', false, styles.action)}
                  aria-label={`${action} ${name}`}
                  isDisabled={disabled || unavailable}
                  onPress={() => {
                    if (selected) {
                      if (!matches) focusElement(searchInput.current);
                      onRemove(entry.id);
                    } else onSelect(entry.id);
                  }}
                >
                  {action}
                </Button>
              </div>
            );
          })}
        <Presence>{failure}</Presence>
      </div>
      {scopeHelp ? (
        <p id={helpId} className={styles.meta}>
          {scopeHelp}
        </p>
      ) : null}
      {fixed.length ? (
        <ul className={styles.fixed} aria-label="Services">
          {fixed.map(({ entry }) => (
            <li key={entry.id}>
              {entry.name}
              <p className={styles.meta}>{entry.description}</p>
            </li>
          ))}
        </ul>
      ) : null}
    </div>
  );
}
