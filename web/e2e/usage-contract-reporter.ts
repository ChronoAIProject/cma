import type { FullConfig, FullResult, Reporter, Suite, TestCase } from '@playwright/test/reporter';
import inventory from '../scripts/ui-contract-inventory.json' with { type: 'json' };

const scenarios = inventory.entries
  .filter((entry) => entry.primitive === 'useAsyncAction' && entry.status === 'migrated')
  .flatMap(({ browser }) => browser.filter(({ config }) => config === 'e2e/usage.config.ts'));

export default class UsageContractReporter implements Reporter {
  private protectedCases: TestCase[] = [];

  onBegin(_config: FullConfig, root: Suite) {
    this.protectedCases = root.suites.flatMap((project) =>
      project.suites.flatMap((file) =>
        file
          .allTests()
          .filter((test) =>
            scenarios.some(
              ({ spec, title }) =>
                `e2e/${file.title}` === spec && test.title.startsWith(`${title} (`),
            ),
          ),
      ),
    );
  }

  async onEnd(result: FullResult) {
    // Discovery has no test results. During execution Playwright reports skipped cases.
    if (result.status !== 'passed') return;
    const skipped = this.protectedCases.filter((test) =>
      test.results.some((attempt) => attempt.status === 'skipped'),
    );
    if (skipped.length === 0) return;
    for (const test of skipped) {
      process.stderr.write(`Protected Usage browser case was skipped: ${test.title}\n`);
    }
    return { status: 'failed' as const };
  }
}
