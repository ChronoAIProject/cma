# Web workflow invariants shared by the repository and build identity contracts.
require 'json'
require 'open3'

WEB_SETUP = 5
WEB_BROWSER_SETUP = ['Production build', 'Install pinned local browser'].freeze

WEB_PREVIEW_CONSUMERS = %w[web-lifecycle web-design web-conversation web-contract-shards].freeze
WEB_BROWSER_JOBS = (['web-journeys'] + WEB_PREVIEW_CONSUMERS).freeze
WEB_STATIC_JOBS = (['web'] + WEB_BROWSER_JOBS - ['web-contract-shards']).freeze
WEB_TEST_JOBS = %w[web-units web-critical-coverage].freeze
WEB_REQUIRED_JOBS = (WEB_TEST_JOBS + ['web-quality']).freeze
WEB_JOBS = (%w[web] + WEB_REQUIRED_JOBS + WEB_BROWSER_JOBS + %w[web-screenshots web-preview web-regressions web-polling]).freeze

WEB_QUALIFICATION_JOBS = (WEB_JOBS - WEB_REQUIRED_JOBS).freeze

def web_legacy_jobs(documents)
  jobs = documents.fetch('ci-web').fetch('jobs').slice('web', *WEB_BROWSER_JOBS)
  journeys = documents.fetch('ci-web-journeys').fetch('jobs')
  require_check(journeys.keys == ['web-journeys'], 'Web journeys must run one named job')
  jobs.merge(journeys)
end

def web_step_jobs(documents)
  web_legacy_jobs(documents).merge(documents.fetch('ci-web-required').fetch('jobs').slice(*WEB_REQUIRED_JOBS))
end

# The reusable call's conclusion includes every job in that workflow.
def check_web_result(documents)
  all = documents.fetch('ci-web').fetch('jobs')
  required = documents.fetch('ci-web-required').fetch('jobs')
  %w[ci-web ci-web-required].each do |name|
    workflow = documents.fetch(name)
    require_check(workflow[true] == {'workflow_call' => {}} &&
      workflow['permissions'] == {'contents' => 'read', 'actions' => 'read'},
      "#{name} must be an isolated reusable workflow with read-only evidence access")
  end
  require_check(required.keys.sort == (WEB_REQUIRED_JOBS + ['web-result']).sort &&
    all.keys.sort == (WEB_QUALIFICATION_JOBS + ['web-qualification-result']).sort,
    'registered Web jobs must be assigned exactly once to the required or qualification workflow')
  check_web_callers(documents)
  require_check(all['web-screenshots'] == {
    'name' => 'Web screenshot regression',
    'uses' => './.github/workflows/ci-web-screenshots.yml',
    'with' => {'compare-only' => true}
  }, 'the Web gate must run the screenshot comparison as a dedicated job')
  require_check(all['web-journeys'] == {
    'name' => 'Web browser: harness and journeys',
    'needs' => ['web-preview'],
    'uses' => './.github/workflows/ci-web-journeys.yml'
  }, 'the Web gate must run the full Web journeys workflow')
  check_web_screenshot_workflow(documents.fetch('ci-web-screenshots'))
  check_web_matrix(documents)
  check_web_qualification(all)
  result = required.fetch('web-result')
  require_check(result['if'] == 'always()' && result['needs'] == WEB_REQUIRED_JOBS &&
    result['name'] == 'Required Web test result' &&
    result['timeout-minutes'] == 5 && result['runs-on'] == 'ubuntu-latest',
    'web-result must always run with exactly the required Web test jobs')
  setup_node = {
    'uses' => required.fetch('web-units').fetch('steps')[1].fetch('uses'),
    'with' => {'node-version' => '24.15.0', 'package-manager-cache' => false}
  }
  contracts = {
    'name' => 'Validate Stage-1 Web contracts',
    'if' => 'always()',
    'run' => <<~BASH
      ruby .github/scripts/web-ci-workflow-contract.rb
      python3 -B -m unittest discover -s .github/scripts/ci_tracks -p 'test_web_result.py'
    BASH
  }
  downloads = {
    'name' => 'Download Web unit and coverage reports',
    'timeout-minutes' => 2,
    'env' => {'GH_TOKEN' => '${{ github.token }}'},
    'run' => <<~BASH
      gh api --paginate --slurp "repos/$GITHUB_REPOSITORY/actions/runs/$GITHUB_RUN_ID/jobs?filter=all&per_page=100" > "$RUNNER_TEMP/web-unit-jobs.json"
      gh run download "$GITHUB_RUN_ID" --pattern 'web-unit-report-*' --dir "$RUNNER_TEMP/web-unit-reports"
    BASH
  }
  gate = {
    'name' => 'Require Web execution evidence',
    'if' => 'always()',
    'env' => {'NEEDS' => '${{ toJSON(needs) }}'},
    'run' => 'python3 -B .github/scripts/ci_tracks/web_result.py'
  }
  require_check(result.fetch('steps') == [required.fetch('web-units').fetch('steps').first, setup_node, contracts, downloads, gate] &&
    !result.key?('continue-on-error'), 'web-result must run the Stage-1 contracts and verify the required execution evidence')
  listed = File.read(File.join(__dir__, 'ci_tracks', 'web_result.py'))[/^JOBS = \((.*?)\)$/, 1].to_s.scan(/"([^"]+)"/).flatten
  require_check(listed == WEB_REQUIRED_JOBS, 'web_result.py must list exactly the required Web jobs')
end

def check_web_callers(documents)
  %w[ci ci-pr-web].each do |workflow|
    jobs = documents.fetch(workflow).fetch('jobs')
    callers = {
      'web' => ['Required Web tests', 'ci-web-required'],
      'web-qualification' => ['Web qualification', 'ci-web']
    }
    callers.each do |id, (name, file)|
      prefix = workflow == 'ci-pr-web' ? (id == 'web' ? '4.2 ' : '4.4 ') : ''
      require_check(jobs[id] == {
        'name' => prefix + name, 'needs' => ['changes'],
        'if' => "needs.changes.outputs.web == 'true'", 'uses' => "./.github/workflows/#{file}.yml"
      }, "#{workflow} must call the isolated #{id} workflow when Web is selected")
    end
    gate = jobs.fetch('gate-web')
    condition = 'always()'
    command = 'python3 -B .github/scripts/ci_tracks/gate.py web'
    if workflow == 'ci'
      condition += " && ((github.event_name != 'schedule' && github.event_name != 'workflow_dispatch') || github.ref == 'refs/heads/develop')"
    else
      command += ' --split'
    end
    steps = gate.fetch('steps')
    require_check(gate['name'] == 'CI / Web' && gate['needs'] == %w[changes web web-images] &&
      gate['if'] == condition && steps.last['run'] == command &&
      !gate.key?('continue-on-error'), "#{workflow} must keep qualification outside CI / Web")
    checkout = steps.first
    require_check(checkout&.keys == ['uses'] && checkout['uses'].to_s.match?(/\Aactions\/checkout@[a-f0-9]{40}\z/),
      "#{workflow} must check out the tested revision before validating Web qualification wiring")
    require_check(steps.length == 3 && steps[1] == {
      'name' => 'Validate Web qualification wiring',
      'run' => 'ruby .github/scripts/web-ci-workflow-contract.rb check'
    }, "#{workflow} must unconditionally validate Web qualification wiring before the track result")
  end
end

def check_web_qualification(jobs)
  summary = jobs.fetch('web-qualification-result')
  collect = {
    'name' => 'Collect qualification execution evidence',
    'timeout-minutes' => 2,
    'env' => {'GH_TOKEN' => '${{ github.token }}'},
    'run' => <<~BASH
      ruby .github/scripts/web-ci-workflow-contract.rb qualification-steps > "$RUNNER_TEMP/web-qualification-steps.json"
      gh api --paginate --slurp "repos/$GITHUB_REPOSITORY/actions/runs/$GITHUB_RUN_ID/jobs?filter=all&per_page=100" > "$RUNNER_TEMP/web-qualification-jobs.json"
    BASH
  }
  report = {
    'name' => 'Summarize Web qualification', 'if' => 'always()',
    'env' => {'NEEDS' => '${{ toJSON(needs) }}'},
    'run' => 'python3 -B .github/scripts/ci_tracks/web_qualification.py'
  }
  require_check(summary['name'] == 'Web qualification result' &&
    summary['if'] == 'always()' && summary['needs'] == WEB_QUALIFICATION_JOBS &&
    summary['runs-on'] == 'ubuntu-latest' && summary['timeout-minutes'] == 5 &&
    !summary.key?('continue-on-error') &&
    summary.fetch('steps') == [jobs.fetch('web').fetch('steps').first, collect, report],
    'qualification summary must always report the complete qualification scope')
end

def web_qualification_steps(documents, pull_request: true)
  web_legacy_jobs(documents).slice(*WEB_STATIC_JOBS).values.to_h do |job|
    work = job.fetch('steps').drop(WEB_SETUP).select { |step| step.key?('run') }
    # The inventory base fetch has no inputs on full-CI events.
    work.reject! { |step| step['name'] == 'Fetch the UI contract inventory base' } unless pull_request
    [job.fetch('name'), work.map { |step| step.fetch('name') }]
  end
end

def check_web_screenshot_workflow(workflow)
  job = workflow.fetch('jobs').fetch('screenshot-regression')
  steps = job.fetch('steps')
  compare = steps.find { |step| step['name'] == 'Compare fixture screenshots' }
  generate = steps.find { |step| step['name'] == 'Generate baseline candidates' }
  projects = %q(--project='${{ matrix.width }}-light' --project='${{ matrix.width }}-dark')
  command = 'node node_modules/playwright/cli.js test --config e2e/screenshot-regression.config.ts'
  require_check(workflow['permissions'] == {'contents' => 'read'} &&
    job['runs-on'] == 'ubuntu-26.04' && !job.key?('if') && !job.key?('continue-on-error') &&
    job['strategy'] == {'fail-fast' => false, 'matrix' => {'width' => [390, 1600]}} &&
    compare && compare['if'] == "github.event_name != 'workflow_dispatch' || inputs.compare-only" &&
    compare['run'] == "#{command} --update-snapshots=none #{projects}" &&
    !compare.key?('continue-on-error') && generate &&
    generate['if'] == "github.event_name == 'workflow_dispatch' && !inputs.compare-only" &&
    generate['run'] == "#{command} --update-snapshots=all #{projects}",
    'screenshot comparisons must be required and full baseline updates must be manual')
end

def check_web_jobs(documents)
  job_map = web_step_jobs(documents)
  jobs = job_map.values_at('web', *WEB_BROWSER_JOBS, *WEB_REQUIRED_JOBS)
  setup = jobs.first.fetch('steps').take(WEB_SETUP)
  require_check(setup.last&.fetch('name', nil) == 'Install (lockfile integrity)', 'Web setup prefix differs')
  require_check(job_map.reject { |name, _| name == 'web-quality' }.all? { |name, job|
    runner = WEB_BROWSER_JOBS.include?(name) ? 'ubuntu-24.04' : 'ubuntu-latest'
    job.fetch('steps').take(WEB_SETUP) == setup && job['runs-on'] == runner &&
      job['defaults'] == {'run' => {'working-directory' => 'web'}} && job['timeout-minutes'] == 60 &&
      (job.keys - %w[name runs-on defaults steps timeout-minutes strategy needs]).empty? &&
      job.fetch('needs', []) == (WEB_PREVIEW_CONSUMERS.include?(name) ? ['web-preview'] : [])
  }, 'Web job setup, runner, directory or bound differs')
  names = jobs.flat_map { |job| job.fetch('steps').drop(WEB_SETUP).map { |s| s['name'] } }
  owned = names - WEB_BROWSER_SETUP
  require_check(names.none?(&:nil?) && owned.uniq.size == owned.size, 'a Web step must run in exactly one job')
  check_web_units(job_map.reject { |name, _| name == 'web-contract-shards' })
  check_web_quality(job_map.fetch('web-quality'), setup)
  require_check(job_map.fetch('web').fetch('steps').none? { |step|
    ['npm run lint', 'npm run typecheck'].include?(step['run'])
  }, 'Web qualification must not repeat the required lint or typecheck command')
  check_web_preview(documents)
  browser_jobs = job_map.values_at(*WEB_BROWSER_JOBS)
  other_jobs = job_map.values_at('web', *WEB_REQUIRED_JOBS)
  WEB_BROWSER_SETUP.each do |producer|
    copies = browser_jobs.map { |job| job.fetch('steps').select { |s| s['name'] == producer } }
    require_check(other_jobs.all? { |job| job.fetch('steps').none? { |s| s['name'] == producer } } &&
      copies.all? { |found| found.size == 1 } && copies.flatten(1).uniq.size == 1,
      "#{producer} must be identical in each browser job")
  end
end

def check_web_units(jobs)
  require_check(jobs['web-units']['name'] == 'Web units (${{ matrix.shard }}/4)' &&
    jobs['web-critical-coverage']['name'] == 'Web critical coverage' &&
    jobs['web-units']['strategy'] == {
    'fail-fast' => false, 'max-parallel' => 4, 'matrix' => {'shard' => [1, 2, 3, 4]}
  } && jobs.reject { |name, _| name == 'web-units' }.values.none? { |job| job.key?('strategy') },
    'Web units must run all four native shards independently')
  steps = {
    'web-units' => ['Run complete Web unit shard', 'node scripts/ci-unit.mjs shard "$SHARD"',
      {'SHARD' => '${{ matrix.shard }}'}, 'Upload Web unit shard report', 'shard-${{ matrix.shard }}'],
    'web-critical-coverage' => ['Measure critical Web coverage', 'node scripts/ci-unit.mjs coverage',
      nil, 'Upload critical Web coverage report', 'coverage']
  }
  steps.each do |job, (name, command, env, upload_name, suffix)|
    run = {'name' => name, 'run' => command}
    run['env'] = env if env
    upload = {
      'name' => upload_name, 'if' => '!cancelled()',
      'uses' => 'actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9',
      'with' => {'name' => "web-unit-report-${{ github.run_attempt }}-#{suffix}",
        'path' => '${{ runner.temp }}/web-unit-report/', 'if-no-files-found' => 'error', 'retention-days' => 7}
    }
    require_check(jobs.fetch(job).fetch('steps').drop(WEB_SETUP) == [run, upload],
      "#{job} must run its tests and upload the required report")
  end
end

def check_web_quality(job, setup)
  install = setup.last.merge('id' => 'npm-install')
  lint = {'name' => 'Lint', 'timeout-minutes' => 5, 'run' => 'npm run lint'}
  types = {'name' => 'Type check', 'if' => "!cancelled() && steps.npm-install.outcome == 'success'",
    'timeout-minutes' => 5, 'run' => 'npm run typecheck'}
  require_check(job == {
    'name' => 'Web lint and types', 'runs-on' => 'ubuntu-latest',
    'defaults' => {'run' => {'working-directory' => 'web'}}, 'timeout-minutes' => 15,
    'steps' => setup.take(WEB_SETUP - 1) + [install, lint, types]
  }, 'Web lint and types must run both bounded checks after the shared locked setup')
  scripts = JSON.parse(File.read(File.join(__dir__, '../../web/package.json'))).fetch('scripts')
  require_check(scripts.values_at('lint', 'typecheck') == ['eslint . --max-warnings=0', 'tsc --noEmit'],
    'required Web lint and typecheck scripts must enforce their advertised commands')
end

WEB_QUALITY_MUTATIONS = [
  ->(job) { job.delete('timeout-minutes') },
  ->(job) { job['continue-on-error'] = true },
  ->(job) { job['needs'] = ['web-units'] },
  ->(job) { job['steps'][1]['with']['node-version'] = '26' },
  ->(job) { job['steps'][3]['uses'] = 'actions/cache@v4' },
  ->(job) { job['steps'][4]['run'] = 'npm install' },
  ->(job) { job['steps'][-2]['run'] = 'true' },
  ->(job) { job['steps'][-2]['if'] = 'false' },
  ->(job) { job['steps'][-2]['continue-on-error'] = true },
  ->(job) { job['steps'][-1]['run'] = 'true' },
  ->(job) { job['steps'][-1]['if'] = 'success()' },
  ->(job) { job['steps'][-1]['continue-on-error'] = true },
  ->(job) { job['steps'].delete_at(-2) },
  ->(job) { job['steps'].pop },
].freeze

WEB_JOB_MUTATIONS = [
  ->(d) { d['ci-web']['jobs']['web']['steps'].find { |s| s['name'] == 'Restore npm download cache' }['uses'] = 'actions/cache@v4' },
  ->(d) { d['ci-web']['jobs']['web-conversation']['steps'].find { |s| s['name'] == 'Restore npm download cache' }['uses'] = 'actions/cache@v4' },
  ->(d) { d['ci-web']['jobs']['web-conversation']['steps'].find { |s| s.fetch('uses', '').start_with?('actions/setup-node@') }['with']['cache'] = 'npm' },
  ->(d) { d['ci-web']['jobs']['web-conversation']['steps'].delete_at(4) },
  ->(d) { d['ci-web']['jobs']['web-conversation']['runs-on'] = 'ubuntu-latest' },
  ->(d) { d['ci-web-journeys']['jobs']['web-journeys']['runs-on'] = 'ubuntu-latest' },
  ->(d) { d['ci-web']['jobs']['web-lifecycle']['runs-on'] = 'ubuntu-latest' },
  ->(d) { d['ci-web']['jobs']['web-design']['runs-on'] = 'ubuntu-latest' },
  ->(d) { d['ci-web']['jobs']['web-conversation']['continue-on-error'] = true },
  ->(d) { d['ci-web']['jobs']['web-conversation']['timeout-minutes'] = 120 },
  ->(d) { d['ci-web']['jobs'].delete('web-conversation'); d['ci-web']['jobs']['web-qualification-result']['needs'].delete('web-conversation') },
  ->(d) { d['ci-web']['jobs'].delete('web-screenshots'); d['ci-web']['jobs']['web-qualification-result']['needs'].delete('web-screenshots') },
  ->(d) { d['ci-web']['jobs']['web-qualification-result']['needs'].delete('web-screenshots') },
  ->(d) { d['ci-web']['jobs']['web-screenshots']['if'] = 'false' },
  ->(d) { d['ci-web']['jobs']['web-screenshots']['with']['compare-only'] = false },
  ->(d) { d['ci-web-screenshots']['jobs']['screenshot-regression']['steps'].find { |s| s['name'] == 'Compare fixture screenshots' }['continue-on-error'] = true },
  ->(d) { d['ci-web-screenshots']['jobs']['screenshot-regression']['steps'].find { |s| s['name'] == 'Generate baseline candidates' }['if'] = 'true' },
  ->(d) { d['ci-web']['jobs']['web-qualification-result']['needs'].delete('web-design') },
  ->(d) { d['ci-web-required']['jobs']['web-result']['if'] = 'success()' },
  ->(d) { d['ci-web-required']['jobs']['web-result']['needs'].delete('web-quality') },
  ->(d) { d['ci-web-required']['jobs'].delete('web-quality') },
  ->(d) { d['ci-web']['jobs']['web']['steps'] << {'name' => 'Lint', 'run' => 'npm run lint'} },
  ->(d) { d['ci-web']['jobs']['web']['steps'] << {'name' => 'Advisory typecheck', 'run' => 'npm run typecheck'} },
  ->(d) { d['ci-web-required']['jobs'].delete('web-result') },
  ->(d) { d['ci-web-required']['jobs']['web-result']['continue-on-error'] = true },
  ->(d) { d['ci-web-required']['jobs']['web-result']['steps'].last['run'] = 'true' },
  ->(d) { d['ci-web-required']['jobs']['web-result']['steps'].last['if'] = 'false' },
  ->(d) { d['ci-web']['jobs']['web-conversation']['steps'].reject! { |s| s['name'] == 'Install pinned local browser' } },
  ->(d) { d['ci-web-required']['jobs']['web-units']['strategy']['matrix']['shard'].pop },
  ->(d) { d['ci-web-required']['jobs']['web-units']['strategy']['fail-fast'] = true },
  ->(d) { d['ci-web-required']['jobs']['web-units']['steps'].pop },
  ->(d) { d['ci-web-required']['jobs']['web-critical-coverage']['steps'][-2]['continue-on-error'] = true },
  ->(d) { d['ci-web-required']['jobs'].delete('web-critical-coverage'); d['ci-web-required']['jobs']['web-result']['needs'].delete('web-critical-coverage') },
  ->(d) { d['ci-web-required']['jobs']['web-result']['steps'].delete_at(1) },
  ->(d) { d['ci-web']['jobs']['web-conversation']['steps'] << d['ci-web-required']['jobs']['web-units']['steps'][-2].dup },
  ->(d) { d['ci-web']['jobs']['web-conversation']['steps'].find { |s| s['name'] == 'Production build' }['env'].delete('WEB_PREVIEW_PROFILE') },
  ->(d) { d['ci-web-required']['jobs']['web-result']['steps'].find { |s| s['name'] == 'Validate Stage-1 Web contracts' }['run'] = 'true' },
  ->(d) { d['ci-web']['jobs']['web-contract-shards']['strategy']['matrix']['include'].pop },
  ->(d) { d['ci-web']['jobs']['web-contract-shards']['strategy']['fail-fast'] = true },
  ->(d) { d['ci-web']['jobs']['web-contract-shards']['steps'].find { |s| s['id'] == 'browser_contract_shard' }['if'] = 'false' },
  ->(d) { d['ci-web']['jobs']['web-contract-shards']['strategy']['matrix']['include'][-1]['part'] = 3 },
  ->(d) { d['ci-web']['jobs']['web-contract-shards']['steps'].find { |s| s['id'] == 'browser_contract_shard' }['run'] = 'true' },
  ->(d) { d['ci-web']['jobs']['web-contract-shards']['steps'].find { |s| s['id'] == 'browser_contract_shard' }['run'] += " --grep subset\n" },
  ->(d) { d['ci-web']['jobs']['web-contract-shards']['steps'].find { |s| s['id'] == 'browser_contract_shard' }['timeout-minutes'] = 10 },
  ->(d) { d['ci-web']['jobs']['web-contract-shards']['steps'].find { |s| s['id'] == 'browser_contract_shard' }['continue-on-error'] = true },
  ->(d) { d['ci-web']['jobs']['web-contract-shards']['steps'].last['with']['name'] = 'failure' },
  ->(d) { d['ci-web']['jobs']['web-qualification-result']['needs'].delete('web-contract-shards') },
  ->(d) { d['ci-web-regressions']['jobs']['checks']['strategy']['matrix']['include'].pop },
  ->(d) { d['ci-web-polling']['jobs']['observations']['strategy']['matrix']['browser'].pop },
  ->(d) { d['ci-web-browser']['jobs']['browser']['steps'].find { |s| s['name'] == 'Execute and verify browser shard' }['if'] = 'false' },
  ->(d) { d['ci-web-browser']['jobs']['browser']['container']['image'] = 'mcr.microsoft.com/playwright:v1.58.2-noble' },
  ->(d) { d['ci-web-browser']['jobs']['browser']['steps'].find { |s| s['name'] == 'Install the lockfile-pinned browser' }['env'].delete('HOME') },
  ->(d) { d['ci-web-browser']['jobs']['browser']['steps'].find { |s| s['name'] == 'Execute and verify browser shard' }['env']['HOME'] = '/github/home' },
  ->(d) { d['ci-web-preview']['jobs']['preview']['steps'].find { |s| s['name'] == 'Build compiled preview' }['env'].delete('CHRONO_BUILD_SHA') },
  ->(d) { d['ci-web-preview']['jobs']['preview']['strategy']['matrix']['include'].first['html'] = 'true' },
  ->(d) { d['ci-web-preview']['jobs']['preview']['steps'].pop },
  ->(d) { d['ci-web-browser']['jobs']['browser']['steps'].find { |s| s['id'] == 'retry-preview' }.delete('timeout-minutes') },
  ->(d) { d['ci-web-browser']['jobs']['browser']['steps'].find { |s| s['id'] == 'download-preview' }['if'] = 'false' },
  ->(d) { d['ci-web']['jobs']['web-regressions']['needs'].clear },
  ->(d) { d['ci-web-required']['jobs']['web-result']['needs'] << 'web-journeys' },
  ->(d) { d['ci-web-required']['jobs']['web-design'] = d['ci-web']['jobs'].delete('web-design') },
  ->(d) { d['ci-web']['jobs'].delete('web-regressions') },
  ->(d) { d['ci']['jobs'].delete('web-qualification') },
  ->(d) { d['ci-pr-web']['jobs'].delete('web-qualification') },
  ->(d) { d['ci']['jobs']['gate-web']['needs'] << 'web-qualification' },
  ->(d) { d['ci']['jobs']['gate-web']['steps'].last['run'] = 'true' },
  ->(d) { d['ci-pr-web']['jobs']['web']['uses'] = './.github/workflows/ci-web.yml' },
  ->(d) { d['ci']['jobs']['web-qualification']['if'] = 'false' },
  ->(d) { d['ci-web']['jobs']['web-qualification-result']['if'] = 'success()' },
  ->(d) { d['ci-web']['jobs']['web-qualification-result']['steps'].last['run'] = 'true' },
  ->(d) { d['ci-web-required']['jobs']['web-result']['steps'].find { |s| s['name'] == 'Validate Stage-1 Web contracts' }['if'] = 'success()' },
].concat(%w[ci ci-pr-web].flat_map do |workflow|
  gate_steps = ->(documents) { documents.fetch(workflow).fetch('jobs').fetch('gate-web').fetch('steps') }
  qualification_guard = ->(step) { step['name'] == 'Validate Web qualification wiring' }
  remove_guard = ->(documents) { gate_steps.call(documents).reject!(&qualification_guard) }
  [
    remove_guard,
    ->(documents) { gate_steps.call(documents).find(&qualification_guard)['if'] = 'false' },
    ->(documents) { gate_steps.call(documents).find(&qualification_guard)['continue-on-error'] = true },
    ->(documents) { gate_steps.call(documents).first['with'] = {'ref' => 'develop'} },
    ->(documents) do
      remove_guard.call(documents)
      documents.fetch(workflow).fetch('jobs').delete('web-qualification')
    end,
  ]
end).concat(WEB_QUALITY_MUTATIONS.map do |mutate|
  ->(documents) { mutate.call(documents.fetch('ci-web-required').fetch('jobs').fetch('web-quality')) }
end).freeze

def check_web_matrix(documents)
  job = ->(workflow, id) { documents.fetch("ci-web-#{workflow}").fetch('jobs').fetch(id) }
  matrix = ->(workflow, id) { job.call(workflow, id).fetch('strategy').fetch('matrix') }
  consumer = job.call('browser', 'browser')
  execute = consumer.fetch('steps').last(2).first
  install = consumer.fetch('steps').find { |step| step['name'] == 'Install the lockfile-pinned browser' }
  require_check(install&.dig('env', 'HOME') == '/root' && execute.dig('env', 'HOME') == '/root',
    'browser setup and execution must give Firefox a home owned by the container user')
  require_check(consumer['name'] == 'Web browser (${{ inputs.shard }})' &&
    !consumer.key?('if') && !consumer.key?('continue-on-error') &&
    execute['run'] == 'node scripts/ci-browser.mjs' && !execute.key?('if') &&
    !execute.key?('continue-on-error'), 'every browser shard must execute its report verifier')

  regression = matrix.call('regressions', 'checks').fetch('include').map { |row| row.fetch('shard') }
  performance = matrix.call('regressions', 'performance')
  polling = matrix.call('polling', 'observations').fetch('browser').map { |browser| "polling-#{browser}" }
  shards = regression + polling + performance.fetch('browser').product(performance.fetch('slice')).map { |engine, slice| "performance-#{engine}-#{slice}" }
  require_check(shards.uniq == shards, 'duplicate Web browser matrix children')
  source = "import { browserShards } from './web/scripts/ci-browser-inventory.mjs'; console.log(JSON.stringify(Object.keys(browserShards)));"
  output, status = Open3.capture2('node', '--input-type=module', '-e', source, chdir: File.expand_path('../..', __dir__))
  require_check(status.success? && JSON.parse(output).sort == shards.sort, 'required browser inventory diverges from workflow YAML')
  names = shards.to_h { |shard| ["Web browser (#{shard})", execute.fetch('name')] }
  matrix.call('preview', 'preview').fetch('include').each do |row|
    names["Build Web preview (#{row.fetch('profile')})"] = 'Build compiled preview'
  end
  matrix.call('screenshots', 'screenshot-regression').fetch('width').each do |width|
    names["Screenshot regression (#{width}px)"] = 'Compare fixture screenshots'
  end

  contracts = documents.fetch('ci-web').fetch('jobs').fetch('web-contract-shards')
  rows = {'resource-lifecycle' => 2, 'agent-v2' => 4}.flat_map do |suite, total|
    (1..total).map { |part| {'suite' => suite, 'part' => part, 'total' => total} }
  end
  step = contracts.fetch('steps').find { |entry| entry['id'] == 'browser_contract_shard' }
  require_check(contracts['name'] == 'Web browser: ${{ matrix.suite }} (${{ matrix.part }}/${{ matrix.total }})' &&
    contracts['strategy'] == {'fail-fast' => false, 'matrix' => {'include' => rows}} &&
    step && step['name'] == 'Run browser contract shard' && step['timeout-minutes'] == 8 &&
    !step.key?('if') && !step.key?('continue-on-error'),
    'every resource lifecycle and Agent v2 browser shard must run independently within eight minutes')
  command = 'node node_modules/playwright/cli.js test --config "e2e/$BROWSER_SUITE.config.ts" --shard="$BROWSER_SHARD"'
  evidence_dir = '${{ runner.temp }}/cma-browser-contracts'
  require_check(step['run'] == <<~BASH && step['env'] == {
    "$CMA_E2E_BROWSER_PATH" --version
    #{command} --list
    #{command}
  BASH
    'BROWSER_SUITE' => '${{ matrix.suite }}', 'BROWSER_SHARD' => '${{ matrix.part }}/${{ matrix.total }}',
    'CMA_LIFECYCLE_EVIDENCE_DIR' => evidence_dir, 'CMA_AGENT_V2_OUTPUT_DIR' => evidence_dir
  }, 'browser contract shards must run the full assigned selection without retries or filters')
  upload = contracts.fetch('steps').last
  require_check(contracts.fetch('steps').drop(WEB_SETUP).map { |entry| entry.fetch('name') } ==
    (WEB_BROWSER_SETUP + ['Run browser contract shard', 'Browser contract shard failure evidence']) &&
    upload.fetch('uses').match?(/\Aactions\/upload-artifact@[a-f0-9]{40}\z/) &&
    upload['if'] == "failure() && steps.browser_contract_shard.outcome == 'failure'" &&
    upload['with'] == {'name' => '${{ matrix.suite }}-${{ matrix.part }}-of-${{ matrix.total }}-failure',
      'path' => evidence_dir, 'retention-days' => 1},
    'each browser contract shard must upload its own failure evidence')
  require_check(web_legacy_jobs(documents).slice(*WEB_STATIC_JOBS).values.none? { |legacy|
    legacy.fetch('steps').any? { |entry| entry.fetch('run', '').match?(%r{e2e/(resource-lifecycle|agent-v2)\.config\.ts}) }
  }, 'resource lifecycle and Agent v2 must run only in the matrix')
  rows.each do |row|
    names["Web browser: #{row.fetch('suite')} (#{row.fetch('part')}/#{row.fetch('total')})"] = step.fetch('name')
  end

  source = 'import json, web_qualification as q; print(json.dumps([q.JOBS, {name: steps[0] for name, steps in q.MATRIX_STEPS.items()}, q.LEGACY_JOBS]))'
  output, status = Open3.capture2('python3', '-B', '-c', source, chdir: File.join(__dir__, 'ci_tracks'))
  require_check(status.success? && JSON.parse(output) == [WEB_QUALIFICATION_JOBS, names, web_qualification_steps(documents).keys],
    'Web qualification identities diverge from the workflows and registered inventory')
  parent = documents.fetch('ci-web').fetch('jobs')
  %w[web-regressions web-polling].each do |name|
    require_check(parent.fetch(name) == {
      'name' => name == 'web-regressions' ? 'Web browser regression shards' : 'Web hierarchy polling',
      'needs' => ['web-preview'], 'uses' => "./.github/workflows/ci-#{name}.yml"
    }, "#{name} must call its required Web workflow after preview production")
  end
end

def check_web_preview(documents)
  job = documents.fetch('ci-web-preview').fetch('jobs').fetch('preview')
  build = job.fetch('steps').find { |step| step['name'] == 'Build compiled preview' }
  required = {
    'CHRONO_BUILD_SHA' => '${{ github.sha }}',
    'CHRONO_BUILD_ARTIFACT' => "${{ matrix.profile == 'default' && 'promotable' || 'local' }}",
    'NODE_OPTIONS' => '--max-old-space-size=4608',
    'VITE_HTML_PREVIEW_ENABLED' => "${{ matrix.html || 'false' }}",
    'VITE_OUTBOUND_SEPARATE_MESSAGE_ENABLED' => "${{ matrix.outbound || 'false' }}",
    'VITE_FIRST_TEXT_SEND_INTENT_ENABLED' => "${{ matrix.first-send || 'false' }}"
  }
  profiles = [{'profile' => 'default'}, {'profile' => 'html', 'html' => 'true'},
              {'profile' => 'outbound', 'outbound' => 'true'}, {'profile' => 'opening', 'first-send' => 'true'}]
  require_check(job.dig('strategy', 'matrix', 'include') == profiles &&
    !job.key?('if') && !job.key?('continue-on-error') && build && build['env'] == required &&
    !build.key?('if') && !build.key?('continue-on-error') &&
    build['run'] == 'CHRONO_BUILD="git-${GITHUB_SHA:0:12}" npm run build', 'browser gate needs immutable bundle inputs')
  upload = job.fetch('steps').last
  require_check(upload['name'] == 'Upload compiled preview' &&
    upload.fetch('uses', '').match?(/\Aactions\/upload-artifact@[a-f0-9]{40}\z/) &&
    upload.dig('with', 'name') == 'web-preview-${{ matrix.profile }}' &&
    upload.dig('with', 'path') == 'web/dist/' && upload.dig('with', 'if-no-files-found') == 'error' &&
    !upload.key?('if') && !upload.key?('continue-on-error'), 'preview artifacts must match the profile')
  web_legacy_jobs(documents).slice(*WEB_BROWSER_JOBS).each do |name, browser_job|
    download = browser_job.fetch('steps').find { |step| step['name'] == 'Production build' }
    require_check(download && download['run'] == 'bash scripts/ci-preview-download.sh' &&
      download.fetch('timeout-minutes') == 4 && download.dig('env', 'WEB_PREVIEW_PROFILE') == 'default' &&
      !download.key?('if') && !download.key?('continue-on-error'), "#{name} must use a bounded default preview download")
  end

  consumer = documents.fetch('ci-web-browser').fetch('jobs').fetch('browser')
  steps = consumer.fetch('steps')
  require_check(consumer.dig('container', 'image').to_s.match?(/\Amcr\.microsoft\.com\/playwright@sha256:[a-f0-9]{64}\z/) &&
    steps.any? { |step| step['run'] == 'node scripts/ci-pinned-browser.mjs "$BROWSER"' },
    'new browser shards must use the pinned Playwright image and executable')
  first = steps.find { |step| step['id'] == 'download-preview' }
  retry_step = steps.find { |step| step['id'] == 'retry-preview' }
  require_check(first && retry_step && first['with'] == retry_step['with'] &&
    first['with'] == {'name' => 'web-preview-${{ inputs.profile }}', 'path' => 'web/dist'} &&
    first['timeout-minutes'] == 2 && retry_step['timeout-minutes'] == 2 &&
    !first.key?('if') && retry_step['if'] == "steps.download-preview.outcome == 'failure'" &&
    !retry_step.key?('continue-on-error'), 'browser shards must download the matching preview within the deadline')
end

if $PROGRAM_NAME == __FILE__
  require_relative 'workflow-yaml'

  def require_check(value, message)
    raise message unless value
  end

  paths = Dir.glob(File.join(__dir__, '../workflows/ci-web*.yml'))
  paths.concat(%w[ci ci-pr-web].map { |name| File.join(__dir__, "../workflows/#{name}.yml") })
  workflows = paths.to_h do |path|
    [File.basename(path, '.yml'), WorkflowYAML.load_file(path)]
  end
  if ARGV == ['qualification-steps']
    puts JSON.generate(web_qualification_steps(workflows, pull_request: ENV['GITHUB_EVENT_NAME'] == 'pull_request'))
    exit
  end
  validate = ->(documents) { check_web_result(documents); check_web_jobs(documents) }
  validate.call(workflows)
  WEB_JOB_MUTATIONS.each_with_index do |mutate, index|
    copy = Marshal.load(Marshal.dump(workflows))
    mutate.call(copy)
    begin
      validate.call(copy)
    rescue RuntimeError
      next
    end
    abort "Web workflow mutation #{index + 1} was accepted"
  end
  puts "Web workflow contract and #{WEB_JOB_MUTATIONS.length} mutations passed"
end
