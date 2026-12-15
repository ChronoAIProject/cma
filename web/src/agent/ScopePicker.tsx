import './Settings.css';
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
  replace = false,
}: {
  readonly value: readonly string[];
  readonly onChange: (services: readonly string[]) => void;
  readonly disabled: boolean;
  readonly fixed?: readonly string[];
  readonly granted?: readonly string[];
  readonly requested?: readonly string[];
  readonly replace?: boolean;
}) {
  const authoring = useProfileViewsClient()?.authoring;
  const scope = useContext(RouteNavigationContext)?.path;
  const required = [...new Set([...REQUIRED_AGENT_SCOPES, ...fixed, ...requested])];
  return (
    <fieldset className="agent-settings-scopes">
      <legend>Agent key scope</legend>
      <ServicePicker
        scopeHelp="These services are shared by all Agents in this Sandbox."
        granted={granted}
        fixed={required.map((id) => ({
          id,
          reason: REQUIRED_AGENT_SCOPES.some((baseline) => baseline === id)
            ? 'Required'
            : fixed.includes(id)
              ? 'Already granted'
              : 'Requested',
        }))}
        help={
          replace
            ? 'Select the services this Sandbox may use. Unchecking a service revokes access when you save.'
            : 'Choose additional services this task needs. Existing Sandbox permissions remain available.'
        }
        catalog={authoring}
        catalogView="requestable"
        catalogScope={scope}
        value={value.filter((scope) => !required.includes(scope))}
        onChange={(services) => onChange([...required, ...services])}
        disabled={disabled}
      />
    </fieldset>
  );
}
