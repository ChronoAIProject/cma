import type { AgentSettingsView } from '../api/client';

type Permission = AgentSettingsView['permission_mode'];

export const PERMISSION_CHOICES: readonly {
  readonly value: Permission;
  readonly label: string;
  readonly description: string;
}[] = [
  { value: 'guarded', label: 'Guarded', description: 'Asks before sensitive actions.' },
  { value: 'autonomous', label: 'Autonomous', description: 'Acts without routine approval.' },
];
