import { useCallback, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import type { StoredPlatformSettings } from '@cma/client';
import { focusWhenUnclaimed } from '../ui/focusWhenUnclaimed';
import { Button } from '../ui/Button';
import { Timestamp } from './records';
import { settingsLinkTitle } from './settingsSections';
import type { Setting } from './settingsInventory';

type Change = NonNullable<StoredPlatformSettings['setting_changes']>[string];

export function SettingsOverview({ inventory }: { readonly inventory: readonly Setting[] }) {
  return (
    <nav className="operator-settings-overview" aria-label="Settings overview">
      <h3>Settings overview</h3>
      <dl>
        {inventory.map(({ id, title, value }) => (
          <div key={id}>
            <dt>
              <a href={'#setting-' + id}>{settingsLinkTitle(title)}</a>
            </dt>
            <dd>{value}</dd>
          </div>
        ))}
      </dl>
    </nav>
  );
}

function Values({ fields }: { readonly fields: NonNullable<Setting['fields']> }) {
  return (
    <dl className="operator-setting-values">
      {fields.map(([name, value]) => (
        <div key={name}>
          <dt>{name}</dt>
          <dd>{value}</dd>
        </div>
      ))}
    </dl>
  );
}

export function SettingCard({
  setting,
  change,
  canReadAudit,
  disabled,
  onCancel,
  showCancel = false,
  hidden = false,
  children,
}: {
  readonly setting: Setting;
  readonly hidden?: boolean;
  readonly change?: Change;
  readonly canReadAudit: boolean;
  readonly disabled: boolean;
  readonly onCancel?: () => void;
  readonly showCancel?: boolean;
  readonly children?: ReactNode;
}) {
  const [editing, setEditing] = useState(false);
  const [showItems, setShowItems] = useState(false);
  const editButtonRef = useRef<HTMLButtonElement>(null);
  const restoreEditFocus = useRef(false);
  const heading = 'setting-' + setting.id;
  const headingRef = useRef<HTMLHeadingElement>(null);
  useLayoutEffect(() => {
    if (!hidden && window.location.hash === '#' + heading) focusWhenUnclaimed(headingRef.current);
  }, [heading, hidden]);
  const focusEditor = useCallback((editor: HTMLDivElement | null) => {
    editor?.focus();
  }, []);
  useLayoutEffect(() => {
    if (editing || !restoreEditFocus.current) return;
    restoreEditFocus.current = false;
    editButtonRef.current?.focus();
  }, [editing]);
  const cancel = () => {
    if (disabled || !onCancel) return;
    restoreEditFocus.current = true;
    onCancel();
    setEditing(false);
  };
  return (
    <section hidden={hidden} className="operator-setting-card" aria-labelledby={heading}>
      <header>
        <div>
          <h3 ref={headingRef} id={heading} tabIndex={-1}>
            {setting.title}
          </h3>
          <p className="operator-setting-value">{setting.value}</p>
        </div>
        {children != null && !editing && (
          <Button
            ref={editButtonRef}
            variant="outline"
            size="sm"
            disabled={disabled}
            aria-label={(setting.readOnly ? 'View fields for ' : 'Edit ') + setting.title}
            onClick={() => setEditing(true)}
          >
            {setting.readOnly ? 'View fields' : 'Edit'}
          </Button>
        )}
      </header>
      <p className="operator-notice">{setting.description}</p>
      {setting.fields && <Values fields={setting.fields} />}
      {!!setting.items?.length && (
        <details onToggle={(event) => setShowItems(event.currentTarget.open)}>
          <summary aria-label={`${setting.title} configured values`}>Configured values</summary>
          {showItems && (
            <ul className="operator-setting-items">
              {setting.items.map(({ label, fields }) => (
                <li key={label}>
                  <strong>{label}</strong>
                  <Values fields={fields} />
                </li>
              ))}
            </ul>
          )}
        </details>
      )}
      {setting.details && (
        <details>
          <summary aria-label={`${setting.title} details`}>Details</summary>
          <p className="operator-notice">{setting.details}</p>
        </details>
      )}
      <p className="operator-setting-audit">
        {!canReadAudit ? (
          'Last change requires activity-log permission.'
        ) : change ? (
          <>
            Last changed by {change.actor_name ?? change.actor_reference},{' '}
            <Timestamp value={change.at} /> (SGT)
          </>
        ) : (
          'Last change not recorded'
        )}
      </p>
      {setting.readOnly && <p className="operator-notice">{setting.readOnly}</p>}
      {editing && (
        <div
          className="operator-setting-editor"
          ref={focusEditor}
          tabIndex={-1}
          onKeyDown={(event) => {
            if (
              event.key !== 'Escape' ||
              event.defaultPrevented ||
              event.nativeEvent.isComposing ||
              !onCancel ||
              disabled
            )
              return;
            event.preventDefault();
            event.stopPropagation();
            cancel();
          }}
        >
          {children}
          {showCancel && onCancel ? (
            <div className="operator-actions">
              <Button
                variant="outline"
                disabled={disabled}
                aria-label={'Cancel ' + setting.title}
                onClick={cancel}
              >
                Cancel
              </Button>
            </div>
          ) : null}
        </div>
      )}
    </section>
  );
}
