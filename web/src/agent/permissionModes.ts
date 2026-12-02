import type { AgentSettingsView } from '../api/client';
import { permission } from '../vocabulary/agentSettings';

type Permission = AgentSettingsView['permission_mode'];

export const PERMISSION_CHOICES: readonly {
  readonly value: Permission;
  readonly label: string;
  readonly description: string;
}[] = [
  {
    value: 'guarded',
    label: permission.label('guarded'),
    description: 'Asks before sensitive actions.',
  },
  {
    value: 'autonomous',
    label: permission.label('autonomous'),
    description: 'Acts without routine approval.',
  },
];
