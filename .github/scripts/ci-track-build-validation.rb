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

require_relative 'web-ci-workflow-contract'
