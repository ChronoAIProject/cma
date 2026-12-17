import { useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import type { StoredPlatformSettings } from '@cma/client';
import { focusWhenUnclaimed } from '../ui/focusWhenUnclaimed';
import { SettingPopover } from './SettingPopover';
import { IconEditOutline16 } from '../ui/icons';
import { Button } from '../ui/Button';
import { Timestamp } from './records';
import { settingsLinkTitle } from './settingsSections';
import type { Setting } from './settingsInventory';

type Change = NonNullable<StoredPlatformSettings['setting_changes']>[string];

export function SettingsOverview({ inventory }: { readonly inventory: readonly Setting[] }) {
  return (
    <nav className="operator-settings-overview" aria-label="Settings overview">
      <SettingPopover trigger="Overview" label="Settings overview" title="Saved values">
        <dl className="operator-settings-index">
          {inventory.map(({ id, title, value }) => (
            <div key={id}>
              <dt>
                <a href={'#setting-' + id}>{settingsLinkTitle(title)}</a>
              </dt>
              <dd>{value}</dd>
            </div>
          ))}
        </dl>
      </SettingPopover>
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
  const editButtonRef = useRef<HTMLButtonElement>(null);
  const restoreEditFocus = useRef(false);
  const heading = 'setting-' + setting.id;
  const headingRef = useRef<HTMLHeadingElement>(null);
  useLayoutEffect(() => {
    if (!hidden && window.location.hash === '#' + heading) focusWhenUnclaimed(headingRef.current);
  }, [heading, hidden]);
  const editorRef = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (!editing && !restoreEditFocus.current) return;
    restoreEditFocus.current = false;
    const target = editing ? editorRef.current : editButtonRef.current;
    target?.focus();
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
          <p className="operator-notice">{setting.description}</p>
        </div>
        <span className="operator-setting-value">{setting.value}</span>
        {children != null && !editing && (
          <Button
            ref={editButtonRef}
            icon={setting.readOnly ? undefined : <IconEditOutline16 />}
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
      {setting.fields && <Values fields={setting.fields} />}
      {!!setting.items?.length && (
        <SettingPopover
          trigger="Configured values"
          label={`${setting.title} configured values`}
          title={setting.title}
        >
          <ul className="operator-setting-items">
            {setting.items.map(({ label, fields }) => (
              <li key={label}>
                <strong>{label}</strong>
                <Values fields={fields} />
              </li>
            ))}
          </ul>
        </SettingPopover>
      )}
      {setting.details && (
        <SettingPopover trigger="Details" label={`${setting.title} details`} title={setting.title}>
          <p>{setting.details}</p>
        </SettingPopover>
      )}
      <p className="operator-setting-audit" data-recorded={canReadAudit && !!change}>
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
          ref={editorRef}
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
