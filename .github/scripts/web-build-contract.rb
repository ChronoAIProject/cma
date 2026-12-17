#!/usr/bin/env ruby
require_relative "workflow-yaml"
require_relative "web-ci-workflow-contract"

root = File.expand_path("../..", __dir__)

def require_check(value, message)
  raise message unless value
end

def image_build?(step)
  step["uses"].to_s.start_with?("docker/build-push-action@")
end

def validate(ci, publish, dockerfile)
  check_web_preview(ci.fetch("web_workflows"))
  image_job = ci.fetch("jobs").fetch("images")
  strategy = image_job.fetch("strategy")
  matrix = strategy.fetch("matrix")
  raise "required image architecture missing" unless matrix.keys.sort == %w[architecture component include] &&
    matrix["component"] == '${{ fromJSON(inputs.components) }}' && matrix["architecture"] == ["amd64"] &&
    matrix["include"] == %q(${{ fromJSON(contains(fromJSON(inputs.components), 'web') && '[{"component":"web","architecture":"arm64"}]' || '[]') }})
  raise "Web images must use native runners" unless image_job["runs-on"] ==
    %q(${{ matrix.architecture == 'arm64' && 'ubuntu-24.04-arm' || 'ubuntu-24.04' }})
  raise "both image legs must report" unless strategy["fail-fast"] == false &&
    !image_job.key?("if") && !image_job.key?("continue-on-error")
  result = ci.fetch("jobs").fetch("web-image-result")
  raise "Web image result must require both build executions" unless result["needs"] == ["images"] &&
    result["if"] == %q(!cancelled() && contains(fromJSON(inputs.components), 'web')) &&
    !result.key?("continue-on-error") && result.fetch("steps").last["run"] == <<~BASH
      gh api --paginate --slurp "repos/$GITHUB_REPOSITORY/actions/runs/$GITHUB_RUN_ID/jobs?filter=all&per_page=100" > "$RUNNER_TEMP/web-image-jobs.json"
      python3 -B .github/scripts/ci_tracks/web_image_result.py "$RUNNER_TEMP/web-image-jobs.json"
    BASH
  raise "Web image evidence cannot be optional" if result.fetch("steps").last.key?("if") ||
    result.fetch("steps").last.key?("continue-on-error")
  images = image_job.fetch("steps")
  candidate = images.find { |step| step["id"] == "build-identity" }
  raise "candidate identity missing" unless candidate && candidate["run"] == 'echo "version=git-${GITHUB_SHA:0:12}" >> "$GITHUB_OUTPUT"'
  # CI only qualifies the build. The staging publisher verifies the packaged
  # bundle against its OCI identity before writing any registry references.
  builds = images.select { |step| image_build?(step) }
  raise "one image build required" unless builds.one?
  build = builds.first
  raise "identity must precede the build" unless images.index(candidate) < images.index(build)
  [candidate, build].each do |step|
    raise "image qualification bypassed" if step.key?("if") || step.key?("continue-on-error")
  end
  options = build.fetch("with")
  raise "build must target its runner architecture" unless options["platforms"] == 'linux/${{ matrix.architecture }}'
  raise "CI must only populate the build cache" unless options["push"] == false &&
    options.fetch("load", false) == false && options["outputs"] == "type=cacheonly"
  args = options.fetch("build-args").lines.map(&:strip)
  raise "immutable build inputs missing or overridden" unless args.grep(/^CHRONO_BUILD(_SHA)?(=|$)/).sort == [
    "CHRONO_BUILD=${{ steps.build-identity.outputs.version }}", "CHRONO_BUILD_SHA=${{ github.sha }}"
  ]
  # A release promotes the staging-verified web image and never builds one.
  publish.fetch("jobs").each_value do |job|
    raise "release must not rebuild images" if job.fetch("steps", []).any? { |step| image_build?(step) }
  end
  stages = dockerfile.split(/^FROM /)
  build_stage, runtime = stages[1], stages.last
  { "version" => "CHRONO_BUILD", "revision" => "CHRONO_BUILD_SHA" }.each do |label, name|
    raise "missing build-stage #{name}" unless build_stage.include?("ARG #{name}=") && build_stage.include?("#{name}=$#{name}")
    raise "missing runtime #{label}" unless runtime.include?("ARG #{name}=") &&
      runtime.include?(%Q{org.opencontainers.image.#{label}="${#{name}}"})
  end
  raise "image must require promotable metadata" unless build_stage.include?("CHRONO_BUILD_ARTIFACT=promotable")
end

web_workflows = %w[ci-web ci-web-journeys ci-web-preview ci-web-browser].to_h do |workflow|
  [workflow, WorkflowYAML.load_file(File.join(root, ".github/workflows/#{workflow}.yml"))]
end
ci = {
  "web_workflows" => web_workflows,
  "jobs" => WorkflowYAML.load_file(File.join(root, ".github/workflows/ci-images.yml")).fetch("jobs"),
}
publish = YAML.load_file(File.join(root, ".github/workflows/publish.yml"))
dockerfile = File.read(File.join(root, "web/Dockerfile"))
validate(ci, publish, dockerfile)
build_step = ->(c) { c["jobs"]["images"]["steps"].find { |step| image_build?(step) } }
mutations = [
  ->(c, _p, _d) {
    steps = c.fetch("web_workflows").fetch("ci-web-preview").fetch("jobs").fetch("preview").fetch("steps")
    steps.find { |step| step["name"] == "Build compiled preview" }.fetch("env")["CHRONO_BUILD_ARTIFACT"] = "local"
  },
  ->(c, _p, _d) { c["web_workflows"]["ci-web-journeys"]["jobs"]["web-journeys"]["steps"].reject! { |s| s["name"] == "Production build" } },
  ->(c, _p, _d) { build_step.call(c)["with"]["build-args"].gsub!("CHRONO_BUILD=", "OMITTED_BUILD=") },
  ->(c, _p, _d) { c["jobs"]["images"]["steps"].reject! { |s| image_build?(s) } },
  ->(c, _p, _d) { c["jobs"]["images"]["steps"] << { "uses" => "docker/build-push-action@other" } },
  ->(c, _p, _d) { c["jobs"]["images"]["steps"].reverse! },
  ->(c, _p, _d) { build_step.call(c)["continue-on-error"] = true },
  ->(c, _p, _d) { build_step.call(c)["if"] = "false" },
  ->(c, _p, _d) { build_step.call(c)["with"]["build-args"] << "\nCHRONO_BUILD_SHA=other" },
  ->(c, _p, _d) { build_step.call(c)["with"]["push"] = true },
  ->(c, _p, _d) { build_step.call(c)["with"]["load"] = true },
  ->(c, _p, _d) { build_step.call(c)["with"]["outputs"] = "type=registry" },
  ->(c, _p, _d) { c["jobs"]["images"]["strategy"]["matrix"].delete("include") },
  ->(c, _p, _d) {
    c["jobs"]["images"]["strategy"]["matrix"]["exclude"] = [{"component" => "web", "architecture" => "amd64"}]
  },
  ->(c, _p, _d) { c["jobs"]["images"]["runs-on"] = "ubuntu-24.04" },
  ->(c, _p, _d) { c["jobs"]["images"]["continue-on-error"] = true },
  ->(c, _p, _d) { build_step.call(c)["with"]["platforms"] = "linux/amd64" },
  ->(c, _p, _d) { c["jobs"]["web-image-result"]["needs"] = [] },
  ->(c, _p, _d) { c["jobs"]["web-image-result"]["steps"].last["continue-on-error"] = true },
  ->(_c, p, _d) { p["jobs"]["images"]["steps"] << { "uses" => "docker/build-push-action@10e90e3645eae34f1e60eeb005ba3a3d33f178e8" } },
  ->(_c, _p, d) { d.gsub!("CHRONO_BUILD_SHA=$CHRONO_BUILD_SHA", "MISSING_SHA=yes") },
  ->(_c, _p, d) { d.gsub!("CHRONO_BUILD_ARTIFACT=promotable", "CHRONO_BUILD_ARTIFACT=local") },
  ->(_c, _p, d) { d.gsub!('image.revision="${CHRONO_BUILD_SHA}"', 'image.revision="HEAD"') },
  ->(_c, _p, d) { d.gsub!('image.version="${CHRONO_BUILD}"', 'image.version="dev"') },
]
mutations.each do |mutate|
  inputs = Marshal.load(Marshal.dump([ci, publish, dockerfile]))
  mutate.call(*inputs)
  begin
    validate(*inputs)
  rescue RuntimeError
    next
  end
  abort "web identity regression accepted"
end
puts "Web cache-only build, image identity and mutation checks passed"
