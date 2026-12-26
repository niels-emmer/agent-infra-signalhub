# Security

## Reporting

Report suspected vulnerabilities privately via GitHub's "Report a vulnerability" (Security → Advisories) rather than a public issue.

## Model

signalhub is a **LAN-only** service, bearer-token protected. It stores an append-only event log and accepts events from authenticated agents, from the LAN MQTT broker (mosquitto), and from HMAC-SHA256-signed GitHub webhook deliveries.

- Never expose to the public internet.
- Never commit `.env` or tokens.
- `GITHUB_WEBHOOK_SECRET` absent → `POST /webhooks/github` returns 503 (fail-closed); invalid signatures → 401.
- Inbound event payloads are untrusted: capped at 16 KB, stored as JSON, never executed.
- `GET /healthz` is the only unauthenticated path besides the signed webhook route.
- Threat model: [docs/threat-models/signalhub.md](docs/threat-models/signalhub.md).
