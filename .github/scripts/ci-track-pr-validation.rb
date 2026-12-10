def check_pr_workflows(documents, required)
  require_check(!documents.key?('ci-pr-eg'), 'retired EG workflow would duplicate PR Rust work')
  products = {'repo' => %w[repo], 'am' => %w[am eg], 'web' => %w[web]}
  products.each do |workflow_name, tracks|
    workflow = documents.fetch("ci-pr-#{workflow_name}")
    events = workflow.fetch('on', workflow[true])
    require_check(events == {'pull_request' => {'branches' => %w[develop main],
      'types' => %w[opened reopened synchronize]}},
      'PR workflows must report required checks for all supported events without path filters')
    track_jobs = workflow.fetch('jobs')
    require_check(track_jobs.fetch('changes')['uses'] == './.github/workflows/ci-track-selection.yml',
      'PR workflow must use the shared selector')
    inventory = tracks.flat_map do |track|
      gate_key = "gate-#{track}"
      check_name, prerequisites = required.fetch(gate_key)
      prerequisites -= %w[runtime-images omarchy] if track == 'eg'
      prerequisites -= %w[version-label] if track == 'repo'
      gate = track_jobs.fetch(gate_key)
      require_check(gate['name'] == check_name && gate['if'] == 'always()' &&
        gate['needs'].sort == prerequisites.sort && !gate.key?('continue-on-error') &&
        gate.fetch('steps').last['run'] == "python3 -B .github/scripts/ci_tracks/gate.py #{track} --split",
        'PR product gate must keep its required context and validate every prerequisite')
      check_pr_image_validation(track, track_jobs, gate)
      prerequisites + [gate_key]
    end
    require_check(track_jobs.keys.sort == inventory.uniq.sort, 'PR validation job missing or duplicated')
  end
  check_pr_rust_archive(documents.fetch('ci-pr-am'))
end

def check_pr_rust_archive(workflow)
  require_check(workflow['permissions'] == STAGING_READ_ONLY &&
    workflow['concurrency'] == {'group' => 'pr-validation-${{ github.workflow }}-${{ github.ref }}',
                                'cancel-in-progress' => true},
    'PR Rust validation must remain read-only and cancel only superseded runs')
  jobs = workflow.fetch('jobs')
  producer = jobs.fetch('rust-test-build')
  archive = './.github/workflows/ci-rust-archive.yml'
  selected = ->(track) { "needs.changes.outputs.#{track} == 'true'" }
  require_check(jobs.values.count { |job| job['uses'] == archive } == 1 &&
    producer['uses'] == archive && producer['needs'] == ['changes'] &&
    producer['if'] == %w[am eg approval_contract].map(&selected).join(' || ') &&
    !producer.key?('continue-on-error'), 'PR Rust tracks require one common archive producer')
  %w[am eg].each do |track|
    job = jobs.fetch(track)
    require_check(job['uses'] == './.github/workflows/ci-rust.yml' && job['if'] == selected.call(track) &&
      job['needs'] == %w[changes rust-test-build] && !job.key?('continue-on-error') &&
      job['with'] == {'track' => track, 'packages' => "${{ needs.changes.outputs.#{track}_packages }}"},
      'each selected Rust track must consume the shared archive and its selected packages')
  end
  image = jobs.fetch('eg-images')
  require_check(image['uses'] == './.github/workflows/ci-images.yml' && image['needs'] == ['changes'] &&
    image['with'].fetch('components') == '["cmaeg"]' && !image.key?('continue-on-error'),
    'EG and Two AM must consume the one selected Gateway image job')
end

def pr_workflow_mutations
  jobs = ->(d) { d.fetch('ci-pr-am').fetch('jobs') }
  pr_events = ->(d, track) { d.fetch("ci-pr-#{track}").fetch(true).fetch('pull_request') }
  [
    ->(d) { pr_events.call(d, 'am')['types'].delete('opened') },
    ->(d) { pr_events.call(d, 'am')['types'].delete('synchronize') },
    ->(d) { pr_events.call(d, 'web')['paths-ignore'] = ['README.md'] },
    ->(d) { jobs.call(d)['runtime-images']['if'] = "needs.changes.outputs.am == 'true'" },
    ->(d) { jobs.call(d)['gate-eg']['needs'] << 'runtime-images' },
    ->(d) { d['ci-pr-eg'] = d.fetch('ci-pr-am') },
    ->(d) { jobs.call(d)['rust-test-build']['if'].sub!("needs.changes.outputs.eg == 'true' || ", '') },
    ->(d) { jobs.call(d)['eg']['needs'].delete('rust-test-build') },
    ->(d) { jobs.call(d)['eg-images']['if'] = "needs.changes.outputs.eg == 'true'" },
    ->(d) { jobs.call(d)['two-am-features']['needs'].delete('eg-images') },
    ->(d) { jobs.call(d)['eg-images']['if'].sub!("needs.changes.outputs.two_am_features == 'true' || ", '') },
    ->(d) { jobs.call(d)['eg-images']['if'].sub!("vars.CMA_PR_SKIP_UNCHANGED_IMAGES == 'true'", 'true') },
    ->(d) { jobs.call(d)['gate-eg']['steps'].last['env'].delete('PR_IMAGE_SKIP_ENABLED') },
    ->(d) { jobs.call(d)['gate-am']['steps'].last['env'].delete('PR_IMAGE_SKIP_ENABLED') }
  ]
end
