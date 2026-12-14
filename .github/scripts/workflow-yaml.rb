require 'yaml'

module WorkflowYAML
  def self.load_file(path)
    # Both Web scopes share job setup with GitHub Actions YAML aliases.
    YAML.safe_load(File.read(path), aliases: %w[ci-web ci-web-required].include?(File.basename(path, File.extname(path))))
  end
end
