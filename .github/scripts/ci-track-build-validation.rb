# Validate cache authority and the independently scheduled Web jobs.

def check_staging_image_adoption(documents)
  develop = "vars.CMA_STAGING_RELEASE_ARCHIVE_HANDOFF == 'true' && github.event_name == 'push' && " \
    "github.ref == 'refs/heads/develop' && github.repository == 'ChronoAIProject/cma' && "
  changed_am = "matrix.component == 'api' && contains(fromJSON(inputs.changed_deployables), 'cma-agent-manager')"
  image_job = documents.fetch('ci-images').fetch('jobs').fetch('images')
  require_check(image_job['timeout-minutes'].to_s.gsub(/\s+/, ' ').strip ==
    "${{ #{develop}#{changed_am} && 127 || 95 }}", 'the longer AM image budget must be limited to changed develop images')
  inputs = {
    'ci-images' => ['images', '${{ matrix.component }}',
      "((#{changed_am}) || (matrix.component == 'runtime' && contains(fromJSON(inputs.changed_deployables), 'cma-runtime')))",
      "${{ matrix.component == 'api' && 64 || 32 }}"],
    'ci-omarchy' => ['omarchy', 'runtime-omarchy', "(inputs.staging_lane_changed || github.workflow == 'Runtime Omarchy')", 32]
  }
  inputs.each do |file, (job, component, changed, timeout)|
    steps = documents.fetch(file).fetch('jobs').fetch(job).fetch('steps')
    adopters = steps.select { |step| step['id'] == 'staging-image' }
    require_check(adopters.length == 1, "#{file} must have one staging-image loader")
    loader = adopters.first
    require_check(loader['if'].gsub(/\s+/, ' ').strip == develop + changed &&
      loader['env'] == {'IMAGE_COMPONENT' => component, 'GH_TOKEN' => '${{ github.token }}'} &&
      loader['timeout-minutes'] == timeout && loader['run'] == 'python3 -B .github/scripts/ci_staging_image.py' &&
      !loader.key?('continue-on-error'), "#{file} may adopt only changed develop images with bounded read authority")
    builds = steps.select { |step| step.fetch('uses', '').start_with?('docker/build-push-action@') }
    require_check(!builds.empty? && builds.all? { |step| step['if'] == STAGING_IMAGE_FALLBACK &&
      steps.index(loader) < steps.index(step) }, "#{file} builds from source only when there is no verified adoption")
  end
end

def check_component_cache_writers(documents)
  develop = "github.event_name == 'push' && github.ref == 'refs/heads/develop'"
  writer = "${{ #{develop} }}"
  image_job = documents.fetch('ci-images').fetch('jobs').fetch('images')
  group = "${{ #{develop} && format('cma-develop-ci-image-{0}', matrix.component) || " \
    "format('ci-image-{0}-{1}-{2}', github.run_id, github.run_attempt, matrix.component) }}"
  require_check(image_job['concurrency'] == {'group' => group, 'queue' => 'max', 'cancel-in-progress' => false},
    'develop image jobs must queue per component without cancelling active writers')
  images = image_job.fetch('steps')
  node_setup = ->(s) { s.fetch('uses', '').start_with?('actions/setup-node@') }
  image_nodes = images.select(&node_setup)
  require_check(!image_nodes.empty? && image_nodes.all? { |s|
    s.dig('with', 'package-manager-cache') == false && !s.fetch('with').key?('cache')
  }, 'image Node setup must disable automatic and explicit dependency caching')
  scope = "matrix.component == 'api' && 'cma-am' || matrix.component == 'cmaeg' && 'cma-eg' || matrix.component == 'web' && 'cma-web' || matrix.component"
  builds = images.select { |s| s.fetch('uses', '').start_with?('docker/build-push-action@') }
  legacy = "${{ vars.CMA_LEGACY_BUILDKIT_DRAIN != 'true' && format('type=gha,version=2,scope={0}', #{scope}) || '' }}"
  bounded = "${{ steps.layer-validate.outcome == 'success' && format('type=local,src={0}/cma-layer-cache/restored', runner.temp) || '' }}"
  require_check(builds.size == 2 && builds.all? { |s| s.dig('with', 'cache-from').to_s.lines.map(&:strip) ==
    [legacy, bounded] }, 'both image builds must restore only the allowed component caches')
  exports = builds.map { |s| s.dig('with', 'cache-to') }.compact
  require_check(exports.empty?, 'CI image builds must not publish unbounded layers')
  {'docker/setup-qemu-action' => 'cache-image', 'docker/setup-buildx-action' => 'cache-binary',
   'aquasecurity/trivy-action' => 'cache'}.each do |action, option|
    step = images.find { |s| s.fetch('uses', '').start_with?(action + '@') }
    require_check(step&.dig('with', option) == writer, "#{action} may save a PR cache")
  end
  web_jobs = web_step_jobs(documents).values.map { |job| job.fetch('steps') }
  require_check(web_jobs.all? { |steps|
    web_nodes = steps.select(&node_setup)
    web_nodes.size == 1 && web_nodes.first.dig('with', 'package-manager-cache') == false &&
      web_nodes.first.dig('with', 'cache') == "${{ #{develop} && 'npm' || '' }}"
  }, 'setup-node may save a PR cache')
  writers = (images + web_jobs.flatten(1)).select { |s| s.fetch('uses', '').match?(%r{\Aactions/cache(?:/save)?@}) }
  require_check(writers.size == 1 && writers.first['uses'].start_with?('actions/cache/save@') &&
    writers.first['if'] == "#{STAGING_IMAGE_FALLBACK} && (success() && #{develop} && matrix.component == 'api' && vars.CMA_LAYER_CACHE_WRITER_FLOOR != 'true' && steps.api-cargo-cache-export.outputs.ready == 'true')",
    'only the accepted develop Cargo archive may be saved')
  restore = 'actions/cache/restore@caa296126883cff596d87d8935842f9db880ef25'
  npm = {'path' => '${{ steps.npm-cache.outputs.directory }}',
    'key' => "node-cache-${{ runner.os }}-${{ steps.npm-cache.outputs.architecture }}-npm-${{ hashFiles('web/package-lock.json') }}"}
  database = {'path' => '${{ github.workspace }}/.cache/trivy', 'key' => 'cache-trivy-readonly', 'restore-keys' => 'cache-trivy-'}
  restores = web_jobs.map { |steps| [steps, 'Restore npm download cache', 'Install (lockfile integrity)', npm] }
  restores << [images, 'Restore Trivy databases', 'Vulnerability scan', database]
  restores.each do |steps, name, consumer, inputs|
    index = steps.index { |s| s['name'] == name }
    run = steps.index { |s| s['name'] == consumer }
    require_check(index && run && index < run && steps[index]['uses'] == restore && steps[index]['with'] == inputs &&
      steps[index]['if'] == "github.event_name != 'push' || github.ref != 'refs/heads/develop'",
      "#{name} must restore without saving before #{consumer}")
  end
end

# The Web track runs as parallel jobs. Each opens with the same reviewed setup
# and keeps the track's runner, directory and bound; the bundle build and the
# pinned browser are repeated, identically, only in jobs that consume them, and
# every other step runs in exactly one job.
WEB_SETUP = 5
WEB_PRODUCERS = ['Production build', 'Install pinned local browser'].freeze

WEB_BROWSER_AND_CHECK_JOBS = %w[web web-journeys web-lifecycle web-design web-conversation].freeze
WEB_UNIT_JOBS = %w[web-units web-critical-coverage].freeze
WEB_JOBS = (%w[web] + WEB_UNIT_JOBS + WEB_BROWSER_AND_CHECK_JOBS.drop(1) + ['web-screenshots']).freeze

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
    'uses' => './.github/workflows/ci-web-journeys.yml'
  }, 'the Web gate must run the full Web journeys workflow')
  check_web_screenshot_workflow(documents.fetch('ci-web-screenshots'))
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
  require_check(workflow['permissions'] == {'contents' => 'read'} &&
    job['runs-on'] == 'ubuntu-latest' && !job.key?('if') && !job.key?('continue-on-error') &&
    compare && compare['if'] == "github.event_name != 'workflow_dispatch' || inputs.compare-only" &&
    compare['env'] == {'SNAPSHOT_MODE' => "${{ github.event_name == 'pull_request' && 'missing' || 'none' }}"} &&
    compare['run'] == 'node node_modules/playwright/cli.js test --config e2e/screenshot-regression.config.ts --update-snapshots="$SNAPSHOT_MODE"' &&
    !compare.key?('continue-on-error') && generate &&
    generate['if'] == "github.event_name == 'workflow_dispatch' && !inputs.compare-only" &&
    generate['run'] == 'node node_modules/playwright/cli.js test --config e2e/screenshot-regression.config.ts --update-snapshots=all',
    'screenshot comparisons must be required and full baseline updates must be manual')
end

def check_web_jobs(documents)
  job_map = web_step_jobs(documents)
  jobs = job_map.values_at(*WEB_BROWSER_AND_CHECK_JOBS, *WEB_UNIT_JOBS)
  setup = jobs.first.fetch('steps').take(WEB_SETUP)
  require_check(setup.last&.fetch('name', nil) == 'Install (lockfile integrity)', 'Web setup prefix differs')
  require_check(job_map.all? { |name, job|
    runner = name == 'web-conversation' ? 'ubuntu-24.04' : 'ubuntu-latest'
    job.fetch('steps').take(WEB_SETUP) == setup && job['runs-on'] == runner &&
      job['defaults'] == {'run' => {'working-directory' => 'web'}} && job['timeout-minutes'] == 60 &&
      (job.keys - %w[name runs-on defaults steps timeout-minutes strategy]).empty?
  }, 'Web job setup, runner, directory or bound differs')
  names = jobs.flat_map { |job| job.fetch('steps').drop(WEB_SETUP).map { |s| s['name'] } }
  owned = names - WEB_PRODUCERS
  require_check(names.none?(&:nil?) && owned.uniq.size == owned.size, 'a Web step must run in exactly one job')
  check_web_units(job_map)
  browser_jobs = job_map.values_at(*WEB_BROWSER_AND_CHECK_JOBS.drop(1))
  other_jobs = job_map.values_at('web', *WEB_UNIT_JOBS)
  WEB_PRODUCERS.each do |producer|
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
  ->(d) { d['ci-web']['jobs']['web-conversation']['steps'].find { |s| s['name'] == 'Production build' }['env'].delete('CHRONO_BUILD_ARTIFACT') },
].freeze
