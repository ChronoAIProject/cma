# Web workflow invariants shared by the repository and build identity contracts.
require 'json'
require 'open3'

WEB_SETUP = 5
WEB_BROWSER_SETUP = ['Production build', 'Install pinned local browser'].freeze

WEB_BROWSER_AND_CHECK_JOBS = %w[web web-journeys web-lifecycle web-design web-conversation].freeze
WEB_UNIT_JOBS = %w[web-units web-critical-coverage].freeze
WEB_JOBS = (%w[web] + WEB_UNIT_JOBS + WEB_BROWSER_AND_CHECK_JOBS.drop(1) + %w[web-screenshots web-preview web-regressions web-polling]).freeze

def web_step_jobs(documents)
  jobs = documents.fetch('ci-web').fetch('jobs').slice(*(WEB_BROWSER_AND_CHECK_JOBS + WEB_UNIT_JOBS))
  journeys = documents.fetch('ci-web-journeys').fetch('jobs')
  require_check(journeys.keys == ['web-journeys'], 'Web journeys must run one named job')
  jobs.merge(journeys)
end

# CI / Web sees only the reusable workflow's aggregate result. The always()
# web-result job must need exactly the named Web jobs and require success.
def check_web_result(documents)
  all = documents.fetch('ci-web').fetch('jobs')
  require_check(all.keys.sort == (WEB_JOBS + ['web-result']).sort, 'Web jobs differ from the named Web track')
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
  result = all.fetch('web-result')
  require_check(result['if'] == 'always()' && result['needs'] == WEB_JOBS &&
    result['timeout-minutes'] == 5 && result['runs-on'] == 'ubuntu-latest', 'web-result must always run and need every Web job')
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
    'name' => 'Require every Web job to succeed',
    'if' => 'always()',
    'env' => {'NEEDS' => '${{ toJSON(needs) }}'},
    'run' => 'python3 -B .github/scripts/ci_tracks/web_result.py'
  }
  require_check(result.fetch('steps') == [all.fetch('web').fetch('steps').first, downloads, gate] &&
    !result.key?('continue-on-error'), 'web-result must check every named job result')
  listed = File.read(File.join(__dir__, 'ci_tracks', 'web_result.py'))[/^JOBS = \((.*?)\)$/, 1].to_s.scan(/"([^"]+)"/).flatten
  require_check(listed == WEB_JOBS, 'web_result.py must list the named Web jobs')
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
  browser_names = WEB_BROWSER_AND_CHECK_JOBS.drop(1)
  jobs = job_map.values_at(*WEB_BROWSER_AND_CHECK_JOBS, *WEB_UNIT_JOBS)
  setup = jobs.first.fetch('steps').take(WEB_SETUP)
  require_check(setup.last&.fetch('name', nil) == 'Install (lockfile integrity)', 'Web setup prefix differs')
  require_check(job_map.all? { |name, job|
    runner = browser_names.include?(name) ? 'ubuntu-24.04' : 'ubuntu-latest'
    job.fetch('steps').take(WEB_SETUP) == setup && job['runs-on'] == runner &&
      job['defaults'] == {'run' => {'working-directory' => 'web'}} && job['timeout-minutes'] == 60 &&
      (job.keys - %w[name runs-on defaults steps timeout-minutes strategy needs]).empty? &&
      job.fetch('needs', []) == (%w[web-lifecycle web-design web-conversation].include?(name) ? ['web-preview'] : [])
  }, 'Web job setup, runner, directory or bound differs')
  names = jobs.flat_map { |job| job.fetch('steps').drop(WEB_SETUP).map { |s| s['name'] } }
  owned = names - WEB_BROWSER_SETUP
  require_check(names.none?(&:nil?) && owned.uniq.size == owned.size, 'a Web step must run in exactly one job')
  check_web_units(job_map)
  check_web_preview(documents)
  require_check(job_map.fetch('web').fetch('steps').any? { |step|
    step['name'] == 'Web artifact identity contract' &&
      step['run'].lines.map(&:strip).include?('ruby .github/scripts/web-ci-workflow-contract.rb') &&
      !step.key?('if') && !step.key?('continue-on-error')
  }, 'the Web workflow contract must run on Web changes')
  browser_jobs = job_map.values_at(*browser_names)
  other_jobs = job_map.values_at('web', *WEB_UNIT_JOBS)
  WEB_BROWSER_SETUP.each do |producer|
    copies = browser_jobs.map { |job| job.fetch('steps').select { |s| s['name'] == producer } }
    require_check(other_jobs.all? { |job| job.fetch('steps').none? { |s| s['name'] == producer } } &&
      copies.all? { |found| found.size == 1 } && copies.flatten(1).uniq.size == 1,
      "#{producer} must be identical in each browser job")
  end
end

def check_web_units(jobs)
  require_check(jobs['web-units']['strategy'] == {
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
  ->(d) { d['ci-web']['jobs'].delete('web-conversation'); d['ci-web']['jobs']['web-result']['needs'].delete('web-conversation') },
  ->(d) { d['ci-web']['jobs'].delete('web-screenshots'); d['ci-web']['jobs']['web-result']['needs'].delete('web-screenshots') },
  ->(d) { d['ci-web']['jobs']['web-result']['needs'].delete('web-screenshots') },
  ->(d) { d['ci-web']['jobs']['web-screenshots']['if'] = 'false' },
  ->(d) { d['ci-web']['jobs']['web-screenshots']['with']['compare-only'] = false },
  ->(d) { d['ci-web-screenshots']['jobs']['screenshot-regression']['steps'].find { |s| s['name'] == 'Compare fixture screenshots' }['continue-on-error'] = true },
  ->(d) { d['ci-web-screenshots']['jobs']['screenshot-regression']['steps'].find { |s| s['name'] == 'Generate baseline candidates' }['if'] = 'true' },
  ->(d) { d['ci-web']['jobs']['web-result']['needs'].delete('web-design') },
  ->(d) { d['ci-web']['jobs']['web-result']['if'] = 'success()' },
  ->(d) { d['ci-web']['jobs'].delete('web-result') },
  ->(d) { d['ci-web']['jobs']['web-result']['continue-on-error'] = true },
  ->(d) { d['ci-web']['jobs']['web-result']['steps'].last['run'] = 'true' },
  ->(d) { d['ci-web']['jobs']['web-result']['steps'].last['if'] = 'false' },
  ->(d) { d['ci-web']['jobs']['web-conversation']['steps'].reject! { |s| s['name'] == 'Install pinned local browser' } },
  ->(d) { d['ci-web']['jobs']['web-units']['strategy']['matrix']['shard'].pop },
  ->(d) { d['ci-web']['jobs']['web-units']['strategy']['fail-fast'] = true },
  ->(d) { d['ci-web']['jobs']['web-units']['steps'].pop },
  ->(d) { d['ci-web']['jobs']['web-critical-coverage']['steps'][-2]['continue-on-error'] = true },
  ->(d) { d['ci-web']['jobs'].delete('web-critical-coverage'); d['ci-web']['jobs']['web-result']['needs'].delete('web-critical-coverage') },
  ->(d) { d['ci-web']['jobs']['web-result']['steps'].delete_at(1) },
  ->(d) { d['ci-web']['jobs']['web-conversation']['steps'] << d['ci-web']['jobs']['web-units']['steps'][-2].dup },
  ->(d) { d['ci-web']['jobs']['web-conversation']['steps'].find { |s| s['name'] == 'Production build' }['env'].delete('WEB_PREVIEW_PROFILE') },
  ->(d) { d['ci-web']['jobs']['web']['steps'].find { |s| s['name'] == 'Web artifact identity contract' }['run'] = 'true' },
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
  ->(d) { d['ci-web']['jobs']['web-regressions']['needs'].clear },
].freeze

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

  output, status = Open3.capture2('python3', '-B', '-c', 'import json, web_result; print(json.dumps(web_result.MATRIX_JOBS))',
                                  chdir: File.join(__dir__, 'ci_tracks'))
  require_check(status.success? && JSON.parse(output) == names, 'Web result matrix identities diverge from workflow YAML')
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
  require_check(upload.fetch('uses', '').match?(/\Aactions\/upload-artifact@[a-f0-9]{40}\z/) &&
    upload.dig('with', 'name') == 'web-preview-${{ matrix.profile }}' &&
    upload.dig('with', 'path') == 'web/dist/' && upload.dig('with', 'if-no-files-found') == 'error' &&
    !upload.key?('if') && !upload.key?('continue-on-error'), 'preview artifacts must match the profile')
  web_step_jobs(documents).slice(*WEB_BROWSER_AND_CHECK_JOBS.drop(1)).each do |name, browser_job|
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
    retry_step['if'] == "inputs.profile != 'source' && steps.download-preview.outcome == 'failure'" &&
    !retry_step.key?('continue-on-error'), 'browser preview retry must fetch the same profile within the deadline')
end

if $PROGRAM_NAME == __FILE__
  require_relative 'workflow-yaml'

  def require_check(value, message)
    raise message unless value
  end

  workflows = Dir.glob(File.join(__dir__, '../workflows/ci-web*.yml')).to_h do |path|
    [File.basename(path, '.yml'), WorkflowYAML.load_file(path)]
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
