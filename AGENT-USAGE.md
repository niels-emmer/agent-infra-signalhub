<!-- agent-infra:signalhub:start -->
# signalhub — when your agent should use it

signalhub is a durable event inbox for agents: an append-only log with cursors, so
you can wait for something to happen and leave a message for another agent without
sleep-polling or losing events across restarts.

## When to use

- **Waiting** for another agent, CI, a webhook, or a long job: call `wait_for_events`
  (timeout ≤ 25 s) or `events_since` (carry `next_cursor`). Do not sleep-poll in a loop.
- **Sending** a handoff, blocker, finding or outcome: `publish` a concise `agent.note`
  (subject = repo/task; payload small, no secrets or personal data).
- **On session start or when taking over work**: `events_since` for relevant
  `agent.*` / `ci.*` / `deploy.*` events; `topics` to see what is flowing.

## Flow

1. Read: `events_since(after_id?, types?, subject?, limit?)` → `{events, count, next_cursor}`,
   or `wait_for_events(after_id?, types?, subject?, timeout_seconds?)` to block until
   something arrives. Keep `next_cursor` and pass it as `after_id` next time.
2. Act on the events.
3. Publish: `publish(type="agent.note", subject="<repo-or-task>", payload={from, to?,
   summary, ref?, verdict?}, dedupe_key?)`.

Example payload:

```json
{
  "type": "agent.note",
  "subject": "example-repo",
  "payload": {
    "from": "agent-a",
    "to": "agent-b",
    "summary": "PR #12 is ready for review",
    "ref": "https://example.invalid/pr/12",
    "verdict": "pass"
  },
  "dedupe_key": "example-repo:pr-12:ready"
}
```

## Rules

- One fact per event.
- Payload ≤ 16 KB serialised.
- No secrets or personal data.
- Use `dedupe_key` so republishing the same fact is idempotent.
- Other types exist (`ci.*`, `deploy.*`, `github.*`, `mqtt.*`); call `topics` to see
  what is flowing before filtering by type.

## If signalhub is not connected

Say signalhub is unavailable; do not sleep-poll silently — use the host's messaging
or report.
<!-- agent-infra:signalhub:end -->
