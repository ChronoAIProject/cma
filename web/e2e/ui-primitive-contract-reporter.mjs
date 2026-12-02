import { argv, stderr } from 'node:process';
import { URL } from 'node:url';
import { loadUiContracts } from '../scripts/ui-contracts/load.mjs';

function registeredContracts() {
  return loadUiContracts(new URL('../', import.meta.url)).filter(
    ({ primitive, status, browserSpec }) =>
      status === 'migrated' &&
      (['useFocusRecovery', 'data', 'state', 'form'].includes(primitive) ||
        browserSpec?.startsWith('migration/')),
  );
}

export default class UiPrimitiveContractReporter {
  constructor({ contracts = registeredContracts() } = {}) {
    this.contracts = contracts;
  }

  onBegin(_config, root) {
    this.root = root;
  }

  onEnd(result) {
    // Playwright calls the reporter for --list with no execution attempts.
    if (result.status !== 'passed' || argv.includes('--list')) return;

    const failures = [];
    const projects = this.root?.suites ?? [];
    for (const project of projects) {
      for (const { browserSpec, scenario } of this.contracts) {
        const cases = project.suites
          .filter((file) => file.title.replaceAll('\\', '/') === browserSpec)
          .flatMap((file) => file.allTests())
          .filter(({ title }) => title === scenario || title.startsWith(`${scenario} `));
        if (!cases.length) failures.push(`${project.title}: ${scenario} [missing]`);
        for (const test of cases) {
          const outcomes = test.results.map(({ status }) => status);
          if (!outcomes.length || outcomes.some((status) => status !== 'passed')) {
            failures.push(
              `${project.title}: ${test.title} [${outcomes.join(', ') || 'no result'}]`,
            );
          }
        }
      }
    }
    if (!projects.length && this.contracts.length)
      failures.push('No registered UI primitive browser cases ran.');
    if (!failures.length) return;
    for (const failure of failures) stderr.write(`UI primitive contract: ${failure}\n`);
    return { status: 'failed' };
  }
}
