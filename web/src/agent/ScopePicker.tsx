import styles from './ScopePicker.module.css';
import { useContext } from 'react';
import { useProfileViewsClient } from '../api/context';
import { ServicePicker } from '../profiles/pickers/ServicePicker';
import { RouteNavigationContext } from '../routing/RouteNavigation';
import { REQUIRED_AGENT_SCOPES } from './requiredScopes';

export function ScopePicker({
  value,
  onChange,
  disabled,
  fixed = REQUIRED_AGENT_SCOPES,
  granted = fixed,
  requested = [],
  optionalOnly = false,
}: {
  readonly value: readonly string[];
  readonly onChange: (services: readonly string[]) => void;
  readonly disabled: boolean;
  readonly fixed?: readonly string[];
  readonly granted?: readonly string[];
  readonly requested?: readonly string[];
  readonly optionalOnly?: boolean;
}) {
  const authoring = useProfileViewsClient()?.authoring;
  const scope = useContext(RouteNavigationContext)?.path;
  const required = [...new Set([...REQUIRED_AGENT_SCOPES, ...fixed, ...requested])];
  const pinned = required.map((id) => ({
    id,
    reason: REQUIRED_AGENT_SCOPES.some((baseline) => baseline === id)
      ? 'Required'
      : fixed.includes(id)
        ? 'Already granted'
        : 'Requested',
  }));
  const picker = (
    <ServicePicker
      optionalTools={optionalOnly}
      fixed={pinned}
      granted={granted}
      scopeHelp={
        optionalOnly
          ? 'Tool access is shared by the tasks in this environment.'
          : 'These services are shared by all Agents in this Sandbox.'
      }
      help={
        optionalOnly
          ? 'Tool access is shared by the tasks in this environment.'
          : 'Choose additional services this task needs. Existing Sandbox permissions remain available.'
      }
      catalog={authoring}
      catalogView="requestable"
      catalogScope={scope}
      value={value.filter((scope) => !required.includes(scope))}
      onChange={(services) => onChange([...required, ...services])}
      disabled={disabled}
    />
  );
  if (optionalOnly) return picker;
  return (
    <fieldset className={styles.toolPicker}>
      <legend>Task tool access</legend>
      {picker}
    </fieldset>
  );
}
