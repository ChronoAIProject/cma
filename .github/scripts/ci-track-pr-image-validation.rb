# Verify that only product images can use the default-off PR selection.
PR_IMAGE_CONDITIONS = {
  'am' => {'am-images' => "needs.changes.outputs.am == 'true'",
           'runtime-images' => "needs.changes.outputs.am == 'true' || needs.changes.outputs.eg == 'true'",
           'omarchy' => "needs.changes.outputs.am == 'true' || needs.changes.outputs.eg == 'true'"},
  'eg' => {'eg-images' => "needs.changes.outputs.eg == 'true'"},
  'web' => {'web-images' => "needs.changes.outputs.web == 'true'"}
}.freeze

def check_pr_image_validation(track, jobs, gate)
  return if track == 'repo'

  guard = "!(vars.CMA_PR_SKIP_UNCHANGED_IMAGES == 'true' && needs.changes.outputs.pr_image_candidate == 'mongo-validation-only')"
  PR_IMAGE_CONDITIONS.fetch(track).each do |name, original|
    job = jobs.fetch(name)
    condition = "(#{original}) && #{guard}"
    if name == 'eg-images'
      condition = "needs.changes.outputs.two_am_features == 'true' || (#{original} && #{guard})"
    end
    require_check(job['if'] == condition && !job.key?('continue-on-error'),
      'PR product image selection must retain track coverage and the opt-in proof')
  end
  require_check(gate.fetch('steps').last.dig('env', 'PR_IMAGE_SKIP_ENABLED') == '${{ vars.CMA_PR_SKIP_UNCHANGED_IMAGES }}',
    'PR image gate must validate the same opt-in as the image jobs')
end

def check_pr_image_output(workflow)
  event = workflow.fetch('on', workflow[true])
  require_check(event.dig('workflow_call', 'outputs', 'pr_image_candidate', 'value') == '${{ jobs.changes.outputs.pr_image_candidate }}' &&
    workflow.dig('jobs', 'changes', 'outputs', 'pr_image_candidate') == '${{ steps.select.outputs.pr_image_candidate }}',
    'PR image candidate must come from the required selector')
end
