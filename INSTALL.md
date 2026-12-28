# Install signalhub into your agent

## Ask your agent

Copy this prompt (replace `192.0.2.10` with your server's LAN address):

```
Install the agent-infra signalhub MCP server for me.

Read these first:
- https://raw.githubusercontent.com/niels-emmer/agent-infra-signalhub/main/INSTALL.md
- https://raw.githubusercontent.com/niels-emmer/agent-infra-signalhub/main/API.md
- https://raw.githubusercontent.com/niels-emmer/agent-infra-signalhub/main/AGENT-USAGE.md

Server: http://192.0.2.10:8792/mcp  (MCP Streamable HTTP)
Auth:   Authorization: Bearer $SIGNALHUB_MCP_TOKEN   (token in ~/.config/opencode/agent-infra.env)

Add it to my OpenCode MCP config as mcp.servers.signalhub (type remote), then verify
with initialize + tools/list and call the `help` tool. Tell me what it can do.

Then make the usage rules always-on: copy the block from AGENT-USAGE.md into my agent's global instructions. For OpenCode, write it to `~/.config/opencode/instructions/agent-infra-signalhub.md` and add that path to the `instructions` array in `~/.config/opencode/opencode.json`. For other hosts, append the delimited block to my global `AGENTS.md` (or `CLAUDE.md` for Claude Code), replacing any existing block between the `agent-infra:signalhub:start`/`agent-infra:signalhub:end` markers. Confirm the instruction file is loaded and call `help`.
```

## Manual steps

1. On the Mac, ensure `SIGNALHUB_MCP_TOKEN=<host MCP_TOKEN>` is in `~/.config/opencode/agent-infra.env` (mode 600; sourced from `~/.zshenv`).
2. Add to `~/.config/opencode/opencode.json` under `mcp.servers`:

   ```json
   "signalhub": {
     "type": "remote",
     "url": "http://192.0.2.10:8792/mcp",
     "headers": { "Authorization": "Bearer {env:SIGNALHUB_MCP_TOKEN}" },
     "disabled": false
   }
   ```

3. Restart the OpenCode service from a fresh shell when convenient (`opencode service restart`).
4. Verify:

   ```sh
   curl -fsS http://192.0.2.10:8792/healthz
   curl -s -o /dev/null -w '%{http_code}\n' -X POST http://192.0.2.10:8792/mcp -H 'Content-Type: application/json' -d '{}'   # 401
   ```

   Then `initialize` + `tools/list` with the bearer token lists 6 tools.

5. Ask your agent to call `help`, `topics`, and `publish` a test `agent.note`, then `events_since`.
6. Install the usage rules so the agent knows when to use signalhub (the delimited block in `AGENT-USAGE.md`):
   - **OpenCode:** write the block to `~/.config/opencode/instructions/agent-infra-signalhub.md` and add that path to the `instructions` array in `~/.config/opencode/opencode.json`.
   - **Other hosts:** append the block to your global `AGENTS.md` (or `CLAUDE.md` for Claude Code), replacing any existing block between the `agent-infra:signalhub:start`/`agent-infra:signalhub:end` markers.

## Notes for agents

- Only `GET /healthz` and `POST /webhooks/github` (HMAC-signed) are unauthenticated.
- Tool list: `help`, `publish`, `events_since`, `wait_for_events`, `get_event`, `topics`.
- Cursor pattern: keep the last seen `id`; pass `after_id` on the next `events_since`/`wait_for_events`.
- MQTT events look like `mqtt.sensors.power.p1meter.actual_consumption` (subject = raw topic).
- GitHub events look like `github.push` (subject = repo full_name).
- Usage contract: `AGENT-USAGE.md` (mirrored in MCP `instructions` and tool descriptions).

## Offboarding (removing the service)

1. **OpenCode:** remove `mcp.servers.signalhub` from `~/.config/opencode/opencode.json`; delete the `SIGNALHUB_MCP_TOKEN` line from `~/.config/opencode/agent-infra.env`; restart the OpenCode service.
2. **NanoClaw:** `ncl groups config remove-mcp-server --id <group-id> --name signalhub`; delete `signalhub.token` from the group folder; sync `container.json`; restart the group.
3. **Keyward:** remove the `signalhub` backend from `KEYWARD_BACKENDS` and delete `/run/secrets/signalhub_token`; restart keyward. Scoped principals that reference `signalhub:*` or `signalhub:<tool>` are revoked or updated.
4. **Atlas:** unregister the service (`DELETE /v1/services/{id}`).
5. **Host:** `cd /home/deploy/docker/agent-infra-signalhub && docker compose down`; delete the deploy dir; `docker volume rm agent-infra-signalhub-data` (the event log — delete the data first if you want it gone); `docker rmi agent-infra-signalhub:latest`. If `GITHUB_WEBHOOK_SECRET` was set, drop any public forward to `/webhooks/github` as well.
6. **Usage rules:** delete `~/.config/opencode/instructions/agent-infra-signalhub.md` and its path from the `instructions` array in `~/.config/opencode/opencode.json`; or delete the `agent-infra:signalhub:start`…`agent-infra:signalhub:end` block from your global `AGENTS.md`/`CLAUDE.md`.
7. **Bookkeeping:** remove the rows from gbrain `notes/home-lan-services` and the `agent-infra-signalhub` entry from the environment snapshot.
