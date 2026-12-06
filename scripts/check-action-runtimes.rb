require 'yaml'

# First Node 24 major and recommended replacement.
node24 = {
  'checkout' => [5, 7],
  'cache' => [5, 6],
  'upload-artifact' => [6, 7],
  'setup-python' => [6, 7],
}

abort 'Usage: ruby scripts/check-action-runtimes.rb WORKFLOW...' if ARGV.empty?

failed = false
ARGV.each do |file|
  workflow = YAML.safe_load_file(file, aliases: true)
  workflow.fetch('jobs').each do |job, config|
    config.fetch('steps', []).each_with_index do |step, i|
      ref = step['uses']
      match = %r{\Aactions/([^/@]+)(?:/[^@]+)?@v(\d+)(?:[.-]|\z)}i.match(ref.to_s)
      next unless match

      action, major = match.captures
      first, replacement = node24[action.downcase]
      next unless first && major.to_i < first

      warn "#{file}: #{job} step #{i + 1}: #{ref} predates Node 24; use actions/#{action.downcase}@v#{replacement}"
      failed = true
    end
  end
end
exit 1 if failed
