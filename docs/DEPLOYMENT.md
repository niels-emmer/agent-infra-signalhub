# Deployment — server

Target: `server` (`ssh server`, 192.0.2.10, user `deploy`, amd64).

Placeholders: `server` = host alias, `deploy` = deploy user, `192.0.2.10` = host LAN IP.
Compose dir: `/home/deploy/docker/agent-infra-signalhub/`.
URL: `http://192.0.2.10:8792` — LAN only, never behind nginx-proxy-manager.

## Build

Verified 2026-12-26 the host reaches docker.io/crates.io/GitHub → build natively on the host:

```sh
rsync -a --delete --include '.env.example' --exclude '.env' --exclude '.env.*' \
  --exclude '.git' --exclude 'target' ./ server:/home/deploy/docker/agent-infra-signalhub/
ssh server 'cd /home/deploy/docker/agent-infra-signalhub && docker build -t agent-infra-signalhub:latest . && docker compose up -d --no-build'
```

Fallback: build `linux/amd64` on the Mac, `docker save | gzip`, rsync, `docker load`.

## Host `.env`

`/home/deploy/docker/agent-infra-signalhub/.env` (mode 600, created once):

```
MCP_TOKEN=<64 hex from `openssl rand -hex 32`>
LAN_IP=192.0.2.10
PORT=8792
PUBLIC_BASE_URL=http://192.0.2.10:8792
```

`GITHUB_WEBHOOK_SECRET` is optional: add `GITHUB_WEBHOOK_SECRET=<long random>` to enable
`/webhooks/github`; unset → 503. Compose sets `MQTT_URL=mqtt://192.0.2.10:1883` and
`MQTT_TOPICS=sensors/power/p1meter/#`.

## What runs

- `agent-infra-signalhub`, image `agent-infra-signalhub:latest`, port `192.0.2.10:${PORT:-8792}:8792`.
- Volume `agent-infra-signalhub-data:/data` (SQLite). Network `agent-infra-signalhub-net`.
- Hardening: uid 10001, read_only, tmpfs /tmp 64 MB, cap_drop ALL, no-new-privileges, mem 256m, pids 128, healthcheck, log rotation.
- MQTT connects to `192.0.2.10:1883` (mosquitto on the host).

## Verification checklist

```sh
ssh server 'docker ps --filter name=agent-infra-signalhub --format "{{.Names}} {{.Status}} {{.Ports}}"'
ssh server 'ss -tlnp | grep 8792'                    # 192.0.2.10:8792 only
curl -fsS http://192.0.2.10:8792/healthz
curl -s -o /dev/null -w '%{http_code}\n' -X POST http://192.0.2.10:8792/mcp -H 'Content-Type: application/json' -d '{}'   # 401
```

With the token: `initialize` + `tools/list` (6 tools); `publish`/`events_since`/`topics` round-trip;
the MQTT adapter produces `mqtt.sensors.power.p1meter.*` events within ~60 s (P1 meter publishes
every 10–30 s); `/openapi.json` 200; webhook 503 without secret. Optional webhook test on the host
with a temporary secret + openssl signature.

## Rollback

Record previous image id, `docker tag <prev> agent-infra-signalhub:latest && docker compose up -d --no-build`. Schema additive-only.
