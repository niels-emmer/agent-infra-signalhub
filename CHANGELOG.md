# Changelog

## [Unreleased]

- Agent usage contract: MCP server `instructions`, tool descriptions and `help` now say when to use
  signalhub (wait instead of sleep-polling; publish handoffs/blockers/findings/outcomes as `agent.note`;
  check `events_since`/`topics` at session start). New `AGENT-USAGE.md` (delimited block) and
  `INSTALL.md` steps to install it as always-on instructions.

## [0.1.0] — 2026-12-26

- Initial release: append-only event log with cursors, dedupe, filters, topics, retention prune;
  MQTT subscriber (mosquitto, plain MQTT); signed GitHub webhook receiver; 6 MCP tools; REST
  `/v1/events` + `/v1/topics`; OpenAPI + `x-mcp-tools`; CLI; hardened container.
