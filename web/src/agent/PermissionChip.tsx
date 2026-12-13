import { useState } from 'react';
import type { AgentSettingsView } from '../api/client';
import { Menu } from '../ui/Menu';
import { IconChevronUpOutline14 } from '../ui/icons';
import { IconShieldOutline16 } from '../ui/glyphs';
import { PERMISSION_CHOICES } from './permissionModes';
import { permissionLabel } from './settingsChoices';

type Permission = AgentSettingsView['permission_mode'];

/** The composer's permission mode, as a quiet chip opening the shared dropdown (§13). */
export function PermissionChip({
  value,
  appliedValue,
  disabled,
  onChange,
}: {
  readonly value: Permission;
  readonly appliedValue: Permission | undefined;
  readonly disabled: boolean;
  readonly onChange: (value: Permission) => void;
}) {
  const [open, setOpen] = useState(false);
  const label = permissionLabel(value);
  let description = `Selected mode is ${label}. Settings confirmation is pending.`;
  if (appliedValue !== undefined) {
    description = `Current mode is ${permissionLabel(appliedValue)}.`;
    if (appliedValue !== value)
      description += ` ${label} is selected. Use Apply settings to confirm.`;
  }
  return (
    <Menu
      open={open && !disabled}
      placement="agent-settings__permission"
      side="top"
      align="start"
      dense
      label="Permission mode"
      selectedId={value}
      items={PERMISSION_CHOICES.map(({ value, label, description }) => ({
        id: value,
        label,
        role: 'menuitemradio',
        reason: description,
      }))}
      onClose={() => setOpen(false)}
      onSelect={(id) => {
        const chosen = PERMISSION_CHOICES.find((choice) => choice.value === id);
        if (chosen !== undefined) onChange(chosen.value);
        setOpen(false);
      }}
      anchor={
        <button
          type="button"
          className="composer-chip"
          aria-label="Permission mode"
          aria-description={description}
          aria-haspopup="menu"
          aria-expanded={open && !disabled}
          title={description}
          disabled={disabled}
          onClick={() => setOpen((was) => !was)}
        >
          <IconShieldOutline16 />
          <span className="composer-chip__label">{label}</span>
          <IconChevronUpOutline14 className="composer-chip__caret" />
        </button>
      }
    />
  );
}
