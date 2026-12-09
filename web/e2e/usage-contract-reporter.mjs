import { stderr } from 'node:process';
import { browserCoordinates, contracts } from '../scripts/ui-contracts/inventory.mjs';

const config = 'e2e/usage.config.ts';
const scenarios = browserCoordinates(config, {
  ...contracts,
  entries: contracts.entries.filter(({ primitive }) => primitive === 'useAsyncAction'),
});

export default class UsageContractReporter {
  protectedCases = [];

  onBegin(_config, root) {
    this.protectedCases = root.suites.flatMap((project) =>
      project.suites.flatMap((file) =>
        file.allTests().filter((test) => {
          const title = test.titlePath().slice(3).join(' ');
          return scenarios.has(JSON.stringify([config, project.title, `e2e/${file.title}`, title]));
        }),
      ),
    );
  }

  onEnd(result) {
    if (result.status !== 'passed') return;
    const skipped = this.protectedCases.filter((test) =>
      test.results.some((attempt) => attempt.status === 'skipped'),
    );
    if (!skipped.length) return;
    for (const test of skipped)
      stderr.write(`Protected Usage browser case was skipped: ${test.title}\n`);
    return { status: 'failed' };
  }
}
