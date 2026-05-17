# LinkedIn Agent — Technical Specification

**Version:** 0.1 (MVP demo)
**Status:** Draft
**Related:** [`architecture-spec.md`](architecture-spec.md), [`product-spec.md`](product-spec.md)

This document describes **concrete contracts**: HTTP/WebSocket API, database schema, task lifecycle states, module boundaries, configuration, and local dev workflow. It is updated whenever any of these changes in code.

---

## 1. Module boundaries

Maps `architecture-spec.md` §5 onto concrete Rust modules under `core/src/`.

| Module | Owns | Depends on |
|---|---|---|
| `db` | Postgres connection pool, query functions for users/accounts/tasks/action_log, migration runner | sqlx |
| `migrations` | Numbered `.sql` files, runner that bumps `schema_version` | db |
| `cdp` | Chromium subprocess lifecycle, WebSocket connection to CDP, typed commands (navigate, click, type, screenshot, eval) | tokio-tungstenite |
| `automation` | Task kinds, task executor that drives `cdp` to fulfil a task, per-task state machine | cdp, db |
| `scheduler` | In-memory queue, one-task-at-a-time worker (MVP), human-simulation delays | automation |
| `server` | Axum routes, JWT auth, request/response DTOs, WebSocket endpoint | db, scheduler |
| `scraper` | *Stub for MVP* — lead extraction logic will live here | cdp |
| `update` | *Stub for MVP* — manifest fetch, atomic apply, rollback (architecture-spec §9) | — |
| `inference` | *Stub for MVP* — SLM runner (architecture-spec §4.7) | — |

The crate root (`core/src/lib.rs`) re-exports public surface; `core/src/main.rs` is the binary entry point with the `--mode` flag.

---

## 2. Configuration

Read from environment variables, falling back to a `.env` file in the working directory.

| Variable | Required | Example | Purpose |
|---|---|---|---|
| `DATABASE_URL` | yes | `postgres://linkedin_agent:dev@localhost:5432/linkedin_agent` | Postgres connection string |
| `JWT_SECRET` | yes | 32+ random bytes (base64) | HS256 signing key for auth tokens |
| `CHROMIUM_PATH` | yes | `./artifacts/chromium/chrome-linux64/chrome` | Absolute or workspace-relative path to the Chromium binary |
| `ACCOUNT_PROFILES_DIR` | yes | `./artifacts/profiles` | Parent directory for per-account `--user-data-dir` directories |
| `BIND_ADDR` | no (default `127.0.0.1:8080`) | `0.0.0.0:8080` | Address for the Axum server |
| `RUST_LOG` | no (default `info`) | `linkedin_agent_core=debug,info` | `tracing-subscriber` filter |

---

## 3. Database schema (Postgres)

Migration file: `core/src/migrations/0001_initial_schema.sql`.

```sql
CREATE TABLE schema_version (
    version    INTEGER PRIMARY KEY,
    applied_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE users (
    id            UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    email         TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE accounts (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id         UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind            TEXT NOT NULL,           -- 'linkedin' for MVP
    label           TEXT NOT NULL,           -- user-supplied nickname
    external_email  TEXT NOT NULL,           -- the LinkedIn email
    status          TEXT NOT NULL,           -- 'pending' | 'verifying' | 'active' | 'needs_review' | 'failed'
    profile_dir     TEXT NOT NULL,           -- absolute path to --user-data-dir
    last_error      TEXT,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX idx_accounts_user ON accounts(user_id);

CREATE TABLE tasks (
    id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id     UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    account_id  UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    kind        TEXT NOT NULL,               -- 'send_connection_request' for MVP
    payload     JSONB NOT NULL,              -- kind-specific input (see §5)
    status      TEXT NOT NULL,               -- 'created' | 'queued' | 'running' | 'done' | 'failed' | 'blocked'
    result      JSONB,                       -- kind-specific output / failure reason
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    started_at  TIMESTAMPTZ,
    finished_at TIMESTAMPTZ
);
CREATE INDEX idx_tasks_user ON tasks(user_id);
CREATE INDEX idx_tasks_account ON tasks(account_id);
CREATE INDEX idx_tasks_status ON tasks(status);

CREATE TABLE action_log (
    id          BIGSERIAL PRIMARY KEY,
    task_id     UUID REFERENCES tasks(id) ON DELETE CASCADE,
    account_id  UUID REFERENCES accounts(id) ON DELETE CASCADE,
    event       TEXT NOT NULL,               -- 'navigate' | 'click' | 'type' | 'screenshot' | 'status_change' | ...
    detail      JSONB,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX idx_action_log_task ON action_log(task_id);
CREATE INDEX idx_action_log_account ON action_log(account_id);
```

Notes:
- LinkedIn passwords are **not** stored. They are passed through to Chromium during the verification flow and discarded. Session persistence is via the Chromium `user-data-dir`, which the OS file system protects.
- `password_hash` for app users uses **argon2id** with default parameters.

---

## 4. REST API contract

All routes are JSON in / JSON out. Authenticated routes require `Authorization: Bearer <jwt>`.

### 4.1 Auth

#### `POST /signup`
```json
// Request
{ "email": "alice@example.com", "password": "correct horse battery staple" }
// Response 201
{ "user_id": "…", "token": "eyJ…" }
```

#### `POST /login`
```json
// Request
{ "email": "alice@example.com", "password": "correct horse battery staple" }
// Response 200
{ "user_id": "…", "token": "eyJ…" }
```

JWT claims: `{ "sub": user_id, "exp": now + 7d }`. Algorithm: HS256.

### 4.2 Accounts

#### `POST /accounts` *(auth)*
Creates and immediately verifies a LinkedIn account.
```json
// Request
{
  "kind": "linkedin",
  "label": "Alice's work LinkedIn",
  "external_email": "alice@work.com",
  "external_password": "…"
}
// Response 202
{ "account_id": "…", "status": "verifying" }
```
Verification runs asynchronously. Poll `GET /accounts/:id` or subscribe to `/ws` for status updates.

#### `GET /accounts` *(auth)*
```json
// Response 200
[ { "id": "…", "kind": "linkedin", "label": "…", "external_email": "…", "status": "active", "last_error": null } ]
```

#### `GET /accounts/:id` *(auth)*
Same shape as one entry of `GET /accounts`.

#### `POST /accounts/:id/verify` *(auth)*
Re-runs verification. Use after the user has manually completed a challenge in the Chromium window.
```json
// Request
{ "external_password": "…" }   // optional — supply only if previous attempt didn't reach `active`
// Response 202
{ "account_id": "…", "status": "verifying" }
```

### 4.3 Tasks

#### `POST /tasks` *(auth)*
```json
// Request
{
  "account_id": "…",
  "kind": "send_connection_request",
  "payload": {
    "target_url": "https://www.linkedin.com/in/some-person/",
    "message": "Hi, saw your post on…"   // optional, ≤300 chars
  }
}
// Response 201
{ "task_id": "…", "status": "created" }
```

#### `POST /tasks/:id/start` *(auth)*
```json
// Response 202
{ "task_id": "…", "status": "queued" }
```

#### `GET /tasks/:id` *(auth)*
```json
// Response 200
{
  "id": "…",
  "account_id": "…",
  "kind": "send_connection_request",
  "payload": { … },
  "status": "running",
  "result": null,
  "started_at": "2026-05-16T12:34:56Z",
  "finished_at": null,
  "recent_events": [ { "event": "navigate", "detail": { "url": "…" }, "created_at": "…" } ]
}
```

`recent_events` returns the last 20 `action_log` entries for this task.

---

## 5. Task kinds

### 5.1 `send_connection_request`

**Payload:**
```json
{
  "target_url": "https://www.linkedin.com/in/<handle>/",
  "message": "string, optional, ≤300 chars"
}
```

**Executor behaviour:**
1. Acquire the account's Chromium process (launch if not running).
2. Navigate to `target_url`. If LinkedIn redirects to a login page, the session has expired — mark task `blocked` with reason `session_expired`.
3. Locate the "Connect" button. If absent (already connected, or "Follow"-only profile), mark `failed` with reason `connect_unavailable`.
4. Click "Connect". If a "Add a note" modal appears and `message` is set, click "Add a note", type the message, click "Send".
5. Otherwise click "Send without a note".
6. Wait for the modal to close and for a confirmation state. Mark `done` with `result: { "sent_at": "…" }`.

Failures during navigation, element location, or CDP timeouts → mark `failed` with `result: { "reason": "…", "screenshot_path": "…" }`.

---

## 6. Task lifecycle

```
        created ──/start──▶ queued ──worker pick──▶ running ──┬──▶ done
                                                              ├──▶ failed
                                                              └──▶ blocked
```

- **created** — written to DB, not yet handed to the scheduler.
- **queued** — handed to the in-memory scheduler queue.
- **running** — picked up by the worker; executor has started CDP interactions.
- **done** — task succeeded; `result` describes what was produced.
- **failed** — task hit a non-recoverable error (selector missing, profile not found, etc.). `result.reason` describes why.
- **blocked** — task can't proceed without external intervention (session expired, LinkedIn challenge, account in `needs_review`). User resolves the underlying condition and creates a new task or retries (MVP has no in-place retry endpoint).

State transitions are persisted; the `action_log` table records each transition with `event: "status_change"` and a diff in `detail`.

---

## 7. WebSocket endpoint

`GET /ws` *(auth via `?token=<jwt>` query parameter — browsers can't set headers on a WebSocket upgrade).*

For the MVP only a subset of the messages from `architecture-spec.md` §7.1 are implemented:

**Server → client:**
- `TaskUpdate` — `{ "type": "TaskUpdate", "task_id": "…", "status": "running" }`
- `AccountUpdate` — `{ "type": "AccountUpdate", "account_id": "…", "status": "active" }`

`Screenshot`, `StatsUpdate`, `AgentThought`, `NeedsReview`, and all client-initiated browser-control messages are out of MVP scope (see `product-spec.md` §6).

---

## 8. Chromium launch arguments

For both verification and task execution:

```
$CHROMIUM_PATH \
  --remote-debugging-port=<free port> \
  --user-data-dir=$ACCOUNT_PROFILES_DIR/<account_id> \
  --no-first-run \
  --no-default-browser-check \
  --disable-features=Translate \
  --disable-blink-features=AutomationControlled
```

`--headless` is **not** passed during MVP development — the visible window is the user's manual-intervention surface. A `--headless` flag on the binary can be added once we have a real intervention UX.

---

## 9. Local dev workflow

```bash
# One-time
./ci/setup-chromium.sh
docker run -d --name pg-linkedin -e POSTGRES_USER=linkedin_agent \
  -e POSTGRES_PASSWORD=dev -e POSTGRES_DB=linkedin_agent -p 5432:5432 postgres:16
cp .env.example .env

# Run
cargo run -- --mode=server
```

Exercise the demo flow:

```bash
TOKEN=$(curl -s localhost:8080/signup -d '{"email":"a@b.c","password":"hunter22"}' \
  -H 'content-type: application/json' | jq -r .token)

curl -s localhost:8080/accounts -H "authorization: bearer $TOKEN" -H 'content-type: application/json' \
  -d '{"kind":"linkedin","label":"test","external_email":"…","external_password":"…"}'

# wait until status=active (poll GET /accounts or watch the headed Chromium window)

curl -s localhost:8080/tasks -H "authorization: bearer $TOKEN" -H 'content-type: application/json' \
  -d '{"account_id":"…","kind":"send_connection_request","payload":{"target_url":"https://www.linkedin.com/in/…/","message":"hi"}}'

curl -s -X POST localhost:8080/tasks/<id>/start -H "authorization: bearer $TOKEN"
curl -s localhost:8080/tasks/<id> -H "authorization: bearer $TOKEN" | jq
```

---

## 10. Out-of-scope for this tech spec

These will be added in subsequent revisions when implemented:

- React client integration details
- SQLite alternate driver for desktop mode
- SLM inference contract
- Update agent / manifest schema (architecture-spec §9)
- Multi-tenant deployment hardening
