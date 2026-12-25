(configure-discovery! discovery-release-url discovery-catalog-url discovery-delays)

(for-each (lambda (name) (on name discovery-event))
  '("command" "response" "timer"))
