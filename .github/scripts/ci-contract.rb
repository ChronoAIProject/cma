# frozen_string_literal: true

require_relative "workflow-yaml"

module CIContract
  ROOT = File.expand_path("../..", __dir__)
  class Refusal < StandardError; end

  def self.require!(condition, message)
    raise Refusal, message unless condition
  end

  def self.load_inputs
    Dir.glob(File.join(ROOT, ".github/workflows/*.{yml,yaml}")).to_h do |path|
      [File.basename(path, File.extname(path)), WorkflowYAML.load_file(path)]
    end
  end

  def self.job(workflow, id, name)
    found = workflow.fetch("jobs").fetch(id)
    require!(found["name"] == name, "#{id}: exact check name changed")
    require!(!found.key?("continue-on-error"), "#{id}: job cannot be optional")
    found
  end

  def self.step(job, name, run = nil, condition = nil)
    found = job.fetch("steps").select { |row| row["name"] == name }
    require!(found.length == 1, "missing or duplicate step: #{name}")
    found = found.first
    require!(!found.key?("continue-on-error") && found["if"] == condition, "optional or skipped step: #{name}")
    require!(found["run"] == run, "command changed: #{name}") if run
    found
  end

  def self.order(job, names)
    positions = names.map { |name| job.fetch("steps").index { |row| row["name"] == name } }
    require!(positions.none?(&:nil?) && positions == positions.sort && positions.uniq == positions, "execution order changed: #{names.join(', ')}")
  end

  def self.staging_package_authority(inputs)
    grants = []
    inputs.each do |name, workflow|
      scopes = { "workflow" => workflow["permissions"] }.merge(workflow.fetch("jobs").to_h { |id, row| [id, row["permissions"]] })
      scopes.each do |id, permissions|
        grants << "#{name}:#{id}" if permissions == "write-all" || (permissions.is_a?(Hash) && permissions["packages"] == "write")
      end
    end
    publications = %w[web am eg runtime runtime_omarchy].map { |component| "release_#{component}" }
    allowed = %w[publish:images staging-release:publish omarchy-package-bundle:bundle staging-cd:protected_web
      staging-web-continuity:protected staging-web-continuity-epoch:release staging-cd:release_journey_probe] +
      publications.map { |id| "staging-cd:#{id}" }
    require!(grants.sort == allowed.sort,
      "only the reviewed release entry points may grant package write")
    omarchy_package_bundle_authority(inputs.fetch("omarchy-package-bundle"))
    staging = inputs.fetch("staging-cd")
    staging_events = staging["on"] || staging[true]
    require!(staging_events == { "push" => { "branches" => ["develop"] } },
      "staging publication is develop-push only")
    publications.each do |id|
      require!(staging.dig("jobs", id, "uses") == "./.github/workflows/staging-release.yml",
        "staging package authority must delegate to the reviewed publisher")
    end
    check_journey_publication_authority(staging.fetch("jobs").fetch("release_journey_probe"))
    check_web_publication_authority(inputs)
    release = inputs.fetch("staging-release").fetch("jobs")
    writer = release.fetch("publish")
    require!(writer["permissions"] == { "contents" => "read", "pull-requests" => "read", "actions" => "read", "packages" => "write" } &&
      writer["needs"] == "native" &&
      writer["if"] == "!cancelled() && (needs.native.result == 'success' || needs.native.result == 'skipped') && github.event_name == 'push' && github.ref == 'refs/heads/develop' && github.repository == 'ChronoAIProject/cma'",
      "staging publisher authority changed")
    native = release.fetch("native")
    producer = inputs.fetch("staging-native-image")
    permissions = { "contents" => "read", "actions" => "read" }
    require!(native["uses"] == "./.github/workflows/staging-native-image.yml" && native["permissions"] == permissions &&
      !native.key?("secrets") && (producer["on"] || producer[true]).keys == ["workflow_call"] &&
      producer["permissions"] == permissions && producer.fetch("jobs").keys == ["build"] &&
      !producer.dig("jobs", "build").key?("environment") && !producer.dig("jobs", "build").key?("permissions"),
      "native image producer must retain read-only release authority")
  end

  def self.check_journey_publication_authority(job)
    require!(job["permissions"] == { "contents" => "read", "packages" => "write" } &&
      job["if"] == "github.repository == 'ChronoAIProject/cma' && github.event_name == 'push' && github.ref == 'refs/heads/develop'" &&
      !job.key?("uses") && !job.key?("env") && !job.key?("environment") && !job.key?("secrets"),
      "journey publisher authority changed")
    steps = job.fetch("steps")
    publication = steps.find { |row| row["id"] == "publish" }
    require!(publication && publication["env"] == { "GH_TOKEN" => "${{ github.token }}" } &&
      publication["run"] == "python3 -B .github/scripts/staging_cd_journey_probe.py publish" &&
      publication["if"] == "steps.select.outputs.changed == 'true'" &&
      !publication.key?("continue-on-error") &&
      steps.none? { |row| row != publication && row["env"].to_s.include?("github.token") },
      "journey registry credential must go only to the reviewed publisher")
  end

  def self.check_web_publication_authority(inputs)
    staging = inputs.fetch("staging-cd").fetch("jobs")
    entry = staging.fetch("protected_web")
    wrapper = inputs.fetch("staging-web-continuity")
    epoch = inputs.fetch("staging-web-continuity-epoch")
    [wrapper, epoch].each do |workflow|
      require!((workflow["on"] || workflow[true]).keys == ["workflow_call"], "protected Web cannot run directly")
    end
    parent = wrapper.dig("jobs", "protected")
    release = epoch.dig("jobs", "release")
    require!(entry["uses"] == "./.github/workflows/staging-web-continuity.yml" && entry["name"] == "Publish protected Web" &&
      entry["if"].start_with?("vars.CMA_STAGING_WEB_CONTINUITY == 'true' && ") && !entry.key?("concurrency") &&
      %w[release_web promote_web].all? { |id| staging[id]["if"].start_with?("vars.CMA_STAGING_WEB_CONTINUITY != 'true' && ") } &&
      parent["uses"] == "./.github/workflows/staging-web-continuity-epoch.yml" &&
      parent["concurrency"] == { "group" => "cma-staging-deploy-set", "queue" => "max", "cancel-in-progress" => false } &&
      parent["needs"] == %w[raw verify_controller] && release["needs"] == "observe" &&
      release["uses"] == "./.github/workflows/staging-release.yml" &&
      release.dig("with", "component") == "web" && release.dig("with", "protected_web") == true &&
      !release.key?("secrets"), "protected Web package authority must delegate inside its writer lock")
  end

  BUNDLE_ABSENT = 'python3 -B .github/scripts/omarchy-package-bundle.py absent --repository "$REPOSITORY" --tag "$TAG"'
  BUNDLE_PUSH = 'skopeo copy --preserve-digests --dest-authfile /auth/config.json "oci:/output/layout:$TAG" "docker://ghcr.io/$REPOSITORY:$TAG"'

  # The package bundle writes one new tag of one package, on an explicit
  # dispatch from develop only, with exactly the reviewed pinned actions.
  # Every step runs and fails the run on failure. The tag is proved absent
  # before the build and again on the line before the only push, which goes
  # to the job-level repository.
  def self.omarchy_package_bundle_authority(workflow)
    events = workflow["on"] || workflow[true]
    require!(events.is_a?(Hash) && events.keys == ["workflow_dispatch"] &&
      events.dig("workflow_dispatch", "inputs").keys == ["snapshot"], "package bundle runs only on dispatch")
    require!(workflow["permissions"] == {} && workflow.fetch("jobs").keys == ["bundle"], "package bundle authority changed")
    bundle = workflow.dig("jobs", "bundle")
    require!(bundle["permissions"] == { "contents" => "read", "packages" => "write" } &&
      bundle["if"] == "github.repository == 'ChronoAIProject/cma' && github.ref == 'refs/heads/develop'" &&
      bundle["runs-on"] == "ubuntu-24.04" && bundle.dig("env", "REPOSITORY") == "chronoaiproject/cma-omarchy-packages",
      "package bundle publisher authority changed")
    require!(bundle.fetch("steps").map { |row| row["uses"] }.compact == [
      "actions/checkout@fbc6f3992d24b796d5a048ff273f7fcc4a7b6c09",
      "docker/login-action@c94ce9fb468520275223c153574b00df6fe4bcc9",
    ], "every action with package write authority must remain pinned")
    steps = bundle.fetch("steps")
    require!(!bundle.key?("continue-on-error") && steps.none? { |row| row.key?("continue-on-error") || row.key?("if") },
      "every package bundle step must run, and any failure must fail the run")
    redirected = steps.any? do |row|
      env = row.fetch("env", {})
      !env.is_a?(Hash) || env.key?("REPOSITORY") || row["run"].to_s.match?(/\bREPOSITORY\s*=/)
    end
    require!(!redirected, "package bundle publishes only to its job-level repository")
    refuse, publish = "Refuse an existing tag before building", "Publish the exact verified layout"
    order(bundle, ["Resolve the bundle tag from the committed lock", refuse, "Download, verify and lay out the bundle", publish])
    require!(step(bundle, refuse)["run"].to_s.strip == BUNDLE_ABSENT, "package bundle must prove its tag absent before building")
    commands = step(bundle, publish)["run"].to_s.gsub(/[ \t]*\\\n[ \t]*/, " ").lines.map(&:strip)
    script = steps.map { |row| row["run"].to_s }.join("\n")
    require!(commands.count(BUNDLE_PUSH) == 1 && script.scan(/\bskopeo copy\b/).size == 1 &&
      script.scan(%r{docker://[^\s"']*}).uniq == ["docker://ghcr.io/$REPOSITORY:$TAG"],
      "package bundle must push once, and only to ghcr.io/$REPOSITORY:$TAG")
    push = commands.index(BUNDLE_PUSH)
    require!(commands.first == "set -euo pipefail" && commands.count(BUNDLE_ABSENT) == 1 && push.positive? &&
      commands[push - 1] == BUNDLE_ABSENT && script.scan(/omarchy-package-bundle\.py absent /).size == 2,
      "package bundle must prove its tag absent immediately before pushing")
  end

  KEY_EXPIRY_STEPS = [
    { "uses" => "actions/checkout@fbc6f3992d24b796d5a048ff273f7fcc4a7b6c09", "with" => { "persist-credentials" => false } },
    { "name" => "Check Arch packager key expiry",
      "run" => "python3 -B .github/scripts/omarchy_key_expiry.py --verify-record --fail-days 30" },
  ].freeze

  # The weekly key expiry check fails by name once a key that signs a pinned
  # Omarchy package expires within 30 days, so the failed-run notification
  # reaches someone (#3040), and fails when the committed signing-key record
  # no longer matches the one derived from the locked URLs. It only reads the
  # repository and public package servers, runs on its schedule or an explicit
  # dispatch, and every step runs so that its failure fails the run.
  def self.omarchy_key_expiry_authority(inputs)
    workflow = inputs.fetch("omarchy-key-expiry")
    events = workflow["on"] || workflow[true]
    schedule = events.is_a?(Hash) ? events["schedule"] : nil
    require!(events.is_a?(Hash) && events.keys.sort == %w[schedule workflow_dispatch] && events["workflow_dispatch"] == {} &&
      schedule.is_a?(Array) && schedule.length == 1 && schedule.first.keys == ["cron"] &&
      schedule.first["cron"].to_s.match?(/\A[0-5]?[0-9] (?:1?[0-9]|2[0-3]) \* \* [0-6]\z/),
      "key expiry check runs only weekly or on dispatch")
    require!(workflow["permissions"] == { "contents" => "read" } && workflow.fetch("jobs").keys == ["expiry"],
      "key expiry check authority changed")
    check = job(workflow, "expiry", "Arch packager key expiry")
    require!(check.keys.sort == %w[if name permissions runs-on steps timeout-minutes] &&
      check["if"] == "github.repository == 'ChronoAIProject/cma'" && check["permissions"] == { "contents" => "read" } &&
      check["runs-on"] == "ubuntu-24.04" && check["timeout-minutes"].is_a?(Integer) && check["timeout-minutes"].between?(1, 30),
      "key expiry check must stay read-only, bounded and on a hosted runner")
    require!(check.fetch("steps") == KEY_EXPIRY_STEPS,
      "key expiry check must run exactly the pinned checkout and the unconditional check")
  end

end
