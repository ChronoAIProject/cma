import type { Example } from '../example';
import { MachineScenario, OverviewScenario, ToolsScenario } from './scenarios';

export const group = 'Environment details';

export const examples = [
  { name: 'Environment Overview', render: OverviewScenario },
  { name: 'Environment Tools & Skills', render: ToolsScenario },
  { name: 'Environment Machine', render: MachineScenario },
] satisfies readonly Example[];
