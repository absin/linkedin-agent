# LinkedIn Automation Tool — Architecture Specification

**Version:** 0.1 (pre-implementation)  
**Status:** Draft  
**Scope:** Architecture only — no implementation decisions finalised

---

## 1. Product overview

A LinkedIn outreach automation tool offering two delivery modes from a single shared codebase:

- **Desktop** — native Mac (SwiftUI) and Windows (WinUI 3) apps, automation runs on the user's own machine
- **Server / SaaS** — browser-based React UI, automation runs on a hosted server, user accesses via any device

Both modes share an identical Rust automation core. The delivery mode is a runtime flag, not a separate codebase.

---

## 2. Target platforms

| Platform | UI shell | Delivery |
|---|---|---|
| macOS (Apple Silicon + Intel) | SwiftUI | Desktop app (.app bundle) |
| Windows 10/11 | WinUI 3 (C#) | Desktop app (.exe / MSIX) |
| Any browser | React | SaaS / self-hosted server |

---

## 3. High-level architecture

```
┌─────────────────────────────────────────────────────────┐
│  Client shells  (platform-native or browser)            │
│  SwiftUI (Mac)  │  WinUI 3 (Windows)  │  React (Web)   │
└────────┬─────────────────┬──────────────────┬───────────┘
         │ FFI             │ FFI              │ HTTP + WebSocket
┌────────▼─────────────────▼──────────────────▼───────────┐
│  Platform bridge  (thin per-OS glue, ~200–300 lines)    │
└────────────────────────────┬────────────────────────────┘
                             │
┌────────────────────────────▼────────────────────────────┐
│  Rust core  (100% shared)                               │
│  Automation engine · CDP client · Scheduler             │
│  Lead scraper · Data layer · Update agent               │
│  SLM inference runner · Migration runner                │
└────────────────────────────┬────────────────────────────┘
                             │ CDP over WebSocket (ws://localhost:PORT)
┌────────────────────────────▼────────────────────────────┐
│  Chromium subprocess  (bundled, headed or headless)     │
│  One process per LinkedIn account                       │
└─────────────────────────────────────────────────────────┘
```

---

## 4. Technology decisions

### 4.1 Rust core

All automation logic is written in Rust. Chosen for:

- Compiles to native `.dylib` / `.dll` — no runtime overhead
- Async runtime (`tokio`) handles CDP WebSocket and scheduling natively
- Single binary targets both macOS and Windows from one codebase
- Clean FFI boundary for Swift and C# shells
- Memory safety without GC pauses — important for long-running automation sessions

### 4.2 Browser engine — Chromium

Real Chromium is bundled with the app rather than using the system WebView (WKWebView / WebView2). Rationale:

- LinkedIn automation requires a genuine Chrome fingerprint
- WKWebView (Safari engine) does not support Chrome DevTools Protocol (CDP)
- Consistent, controlled browser version across all user machines
- Session persistence via `--user-data-dir` — user logs in once, cookie survives restarts

Chromium binary is versioned and updated independently of the app via the update pipeline (see §9).

Recommended builds:
- **Chrome for Testing** — Google's official CDP-compatible build
- **Ungoogled Chromium** — alternative with telemetry stripped

### 4.3 Browser control — Chrome DevTools Protocol (CDP)

Direct CDP over WebSocket — no Puppeteer or Playwright. Chromium is launched with:

```
chromium \
  --remote-debugging-port=9222 \
  --user-data-dir=/path/to/profile \
  --no-first-run \
  --no-default-browser-check
```

The Rust core connects via `chrome-remote-interface` patterns implemented directly in Rust using `tokio-tungstenite`. This gives full protocol control with no abstraction layer overhead.

### 4.4 UI shells

| Shell | Language | Framework | Bridge to Rust |
|---|---|---|---|
| macOS | Swift | SwiftUI | C FFI via `@_silgen_name` |
| Windows | C# | WinUI 3 (Windows App SDK) | P/Invoke |
| Web | TypeScript | React | HTTP REST + WebSocket (Axum) |

### 4.5 Web server (server mode only)

`Axum` — Rust's async HTTP framework. Runs inside the same binary as the core when `--mode=server` is passed. Exposes:

- REST API for campaign management, lead data, settings
- WebSocket endpoint for real-time updates and browser preview streaming

### 4.6 Database

| Mode | Database | Rationale |
|---|---|---|
| Desktop | SQLite (per-user file) | Zero config, local, no server |
| Server | PostgreSQL | Multi-tenant, concurrent writes |

Schema migrations are handled identically in both modes via a numbered SQL migration runner embedded in the Rust core (see §8).

### 4.7 Embedded SLM

A small vision-language model runs on-device (desktop) or on-server to power agentic browsing — observing screenshots and deciding next actions. Candidate models:

- `Qwen2.5-VL 3B` — strong vision understanding, ~2GB at 4-bit quantisation
- `moondream2` — ~1.7GB, purpose-built for UI/screenshot understanding
- `SmolVLM 2B` — HuggingFace, fast inference, good for UI tasks

Runtime: `llama.cpp` (GGUF format) via Rust bindings (`llama-cpp-rs`) or local HTTP server. Uses Metal on Apple Silicon, CUDA on Windows/Linux.

The model is distributed and updated via the same artifact pipeline as Chromium (see §9).

---

## 5. Repository structure

```
/
├── core/                   # Rust — shared automation core
│   ├── src/
│   │   ├── cdp/            # Chrome DevTools Protocol client
│   │   ├── automation/     # Action engine, task types
│   │   ├── scheduler/      # Queue, delay engine, rate limiter
│   │   ├── scraper/        # Lead extraction logic
│   │   ├── db/             # SQLite / Postgres data layer
│   │   ├── migrations/     # Numbered .sql migration files
│   │   ├── update/         # Update agent
│   │   ├── inference/      # SLM runner
│   │   └── server/         # Axum HTTP + WebSocket (server mode)
│   └── Cargo.toml
├── mac/                    # Swift — SwiftUI macOS shell
├── windows/                # C# — WinUI 3 Windows shell
├── web/                    # TypeScript — React web shell
├── chromium/               # Chromium build scripts + version pins
└── ci/                     # Build, sign, release pipelines
```

---

## 6. Automation engine

### 6.1 Supported actions

- Profile visit
- Connection request with personalised message
- Follow-up message sequences (configurable delays between steps)
- Profile endorsement
- Lead scraping (name, title, company, profile URL, connection degree)

### 6.2 Human-simulation layer

All actions pass through a delay engine before execution:

- Random inter-action delay: 800ms – 15,000ms (weighted toward 2–5s)
- Daily action limits enforced per account:
  - Connection requests: max ~80/day
  - Profile visits: max ~150/day
  - Messages: max ~100/day
- Session start times randomised — no fixed daily schedule
- Actions ordered with natural variance (not perfectly sequential)

### 6.3 Agentic mode (SLM-assisted)

Two execution modes per action:

**Deterministic** — used for well-known, stable DOM patterns. Direct CDP selector targeting. Fast, zero inference cost.

**Agentic** — used when the page state is unexpected (layout change, modal, warning, CAPTCHA). The SLM receives a screenshot and a task description, reasons about what it sees, and returns a structured action:

```
ACTION: click | type | scroll | done | blocked
TARGET: element description or (x, y) coordinates
REASON: one-sentence explanation
```

The automation core parses this response and executes via CDP. If `blocked` is returned, a `NeedsReview` event is emitted to the UI.

The agentic loop:
1. Take CDP screenshot
2. Submit to SLM with current task context
3. Parse action response
4. Execute via CDP
5. Apply human-like delay
6. Repeat until `done` or `blocked`

---

## 7. Real-time communication protocol

### 7.1 WebSocket message types

**Server → client (outbound):**

| Message | Purpose |
|---|---|
| `Screenshot` | Base64 PNG frame during login/review sessions |
| `TaskUpdate` | Per-action automation progress |
| `StatsUpdate` | Daily counters (connects, visits, replies) |
| `AgentThought` | SLM reasoning log for transparency |
| `NeedsReview` | Human intervention required (includes screenshot) |

**Client → server (inbound):**

| Message | Purpose |
|---|---|
| `BrowserClick` | User clicking in live browser preview |
| `BrowserType` | User typing in live browser preview |
| `BrowserScroll` | User scrolling in live browser preview |
| `LoginConfirmed` | User signals login complete — stops screenshot stream |
| `PauseCampaign` | Pause automation for a campaign |
| `ResumeCampaign` | Resume automation for a campaign |

### 7.2 Browser preview (login / review flow)

The user must occasionally intervene in the browser session — to complete a login challenge (MFA, CAPTCHA, unusual-login prompt), or to resolve a `NeedsReview` state mid-automation. The mechanism for this intervention is an **open question** (see §13: *Login intervention UX*). The candidate approaches:

**(a) Screenshot streaming with CDP replay** — Rust core captures Chromium screenshots at ~600ms intervals and pushes them as `Screenshot` WebSocket messages. The client renders these as images and translates user interactions (click, type, scroll) back to CDP commands. Originally the assumed design, but interaction fidelity is unproven — CAPTCHA solvers, complex MFA UIs, and password managers may not work through coordinate replay.

**(b) Remote desktop (VNC / RDP)** — Server runs Chromium against a virtual display (Xvfb), exposes the display via VNC or noVNC, and embeds the VNC viewer in the web client during login. User gets a real interactive browser. Higher infrastructure cost (VNC server per session), but solves the interactivity problem.

**(c) Native-window passthrough (desktop mode only)** — On desktop, just show the headed Chromium window directly. Trivial; doesn't help server mode.

**(d) Single-machine dev fallback** — During local development, server and user are the same machine. Show headed Chromium directly even in server mode. Used for the MVP demo; not a production answer.

Common across all approaches:
- Intervention is one-time per account — the Chromium `user-data-dir` persists the authenticated session across restarts.
- The session state machine (`LoginPending` → `Active`, `Active` → `NeedsReview` → `Active`) is identical regardless of intervention mechanism.
- On desktop (Swift / WinUI), the same events flow over the FFI bridge as equivalent local channel messages.

---

## 8. Data layer and migrations

### 8.1 Core schema (simplified)

- `accounts` — LinkedIn account credentials and session state
- `campaigns` — outreach campaign configuration and status
- `leads` — scraped profile data, tagged to campaigns
- `lead_status` — per-lead automation state (not_contacted → requested → connected → replied)
- `messages` — message thread history per lead
- `action_log` — immutable log of every automation action taken
- `schema_version` — current migration level

### 8.2 Migration runner

Migrations are numbered SQL files in `/core/migrations/`:

```
0001_initial_schema.sql
0002_add_campaign_status.sql
0003_add_model_inference_log.sql
```

On every app launch, the migration runner:
1. Reads `schema_version` from the database
2. Finds all migration files with a higher number
3. Runs them in order within a transaction
4. Updates `schema_version` on success

Migrations are append-only. Existing migration files are never edited. Rollback of a migration is handled by a new migration file that undoes the change.

---

## 9. Update and delivery pipeline

### 9.1 Independently versioned artifacts

Three artifacts are versioned and updated on independent cadences:

| Artifact | Typical update frequency | Size |
|---|---|---|
| App core (Rust + shells) | Weekly–monthly | ~5–15MB |
| Chromium binary | Monthly–quarterly | ~120MB |
| SLM model weights | Infrequently | ~1.7–2GB |

### 9.2 Manifest

A JSON manifest served from your update server declares the current version of each artifact:

```json
{
  "app": {
    "version": "1.4.2",
    "mac": { "url": "...", "sha256": "..." },
    "win": { "url": "...", "sha256": "..." }
  },
  "chromium": {
    "version": "124.0.6367.60",
    "mac": { "url": "...", "sha256": "..." },
    "win": { "url": "...", "sha256": "..." }
  },
  "model": {
    "version": "slm-linkedin-v2",
    "url": "...",
    "sha256": "...",
    "size_bytes": 1840000000
  }
}
```

### 9.3 On-device update agent

Runs inside the Rust core. On each launch:

1. Fetch manifest from update server
2. Compare each artifact's installed version against manifest
3. For outdated artifacts: download in background (chunked, resumable HTTP)
4. Verify sha256 on completion — delete and retry on mismatch
5. Stage verified download to `/pending/` directory
6. On next launch: atomically rename `current/ → rollback/`, `pending/ → current/`
7. Run data migrations if app core was updated
8. Launch

### 9.4 Atomic apply

File replacement uses OS-level atomic rename operations (never copy-over-write) to prevent partial-update corruption. The three-slot directory pattern:

```
artifacts/{artifact}/
├── current/    ← what is running now
├── pending/    ← downloaded, awaiting next launch
└── rollback/   ← previous version, retained for rollback window
```

### 9.5 Crash detection and rollback

A launch attempt marker is written before starting Chromium or loading the model. If the marker is present on the next launch (indicating a crash), the update agent swaps `rollback/` back to `current/` before proceeding.

### 9.6 Model updates

The SLM model (a `.gguf` file) can be hot-swapped without restarting the app — the inference runner is pointed at the new path after in-flight requests drain. No restart required.

### 9.7 Code signing

- **macOS**: All binaries (app + bundled Chromium) signed with Apple Developer certificate. Notarised for Gatekeeper compatibility. Required for distribution outside the Mac App Store.
- **Windows**: Binaries signed with a code-signing certificate. Required to avoid SmartScreen warnings on download.
- Signing happens in CI before upload to the CDN.

---

## 10. Deployment modes

### 10.1 Desktop mode

```
yourapp --mode=desktop
```

- No HTTP server started
- UI shells communicate with Rust core via FFI / local IPC
- SQLite database stored in user's app data directory
- Chromium runs as a headed subprocess visible to the user (or backgrounded after login)
- All data stays on the user's machine

### 10.2 Server mode

```
yourapp --mode=server --port=8080
```

- Axum HTTP + WebSocket server started
- Multiple LinkedIn accounts managed concurrently
- One Chromium process per active account
- PostgreSQL for multi-tenant data storage
- Chromium runs headless (or with Xvfb virtual display for login streaming)
- Containerised deployment (Docker) — single image for both the Rust binary and bundled Chromium

---

## 11. Security considerations

- LinkedIn session cookies stored in Chromium's `user-data-dir` — never extracted or transmitted
- All artifact downloads verified via sha256 before use
- All distributed binaries code-signed
- Server mode: authentication required before accessing any API endpoint
- Server mode: per-user data isolation at the database level (row-level tenancy)
- No plaintext credential storage — OAuth tokens or encrypted credential store only

---

## 12. What is explicitly out of scope (architecture phase)

- LinkedIn Sales Navigator support
- Multi-platform beyond Mac + Windows + Web
- Email outreach (LinkedIn only)
- Team / seat management (single-user MVP)
- Billing and subscription infrastructure
- Analytics beyond basic daily counters

---

## 13. Open decisions

These are unresolved as of this document and will require decisions before implementation begins:

| Decision | Options | Notes |
|---|---|---|
| SLM model selection | Qwen2.5-VL 3B vs moondream2 vs SmolVLM | Evaluate on LinkedIn UI comprehension benchmarks |
| Chromium distribution | Chrome for Testing vs Ungoogled Chromium | Legal and size implications differ |
| Desktop auto-update UX | Silent background vs user-prompted | Platform conventions differ (Mac vs Windows) |
| Server infrastructure | Self-hosted (Hetzner) vs AWS/GCP | Cost vs control tradeoff |
| Mac App Store distribution | Yes (sandboxing constraints) vs direct | Sandboxing may conflict with Chromium subprocess spawning |
| Login intervention UX | Screenshot streaming vs VNC/RDP vs native window vs single-machine dev fallback | §7.2 — screenshot-streaming interactivity unproven for CAPTCHA/MFA. MVP uses single-machine fallback; production answer is undecided. |

---

*This document covers architecture decisions made through the initial design phase. Implementation specifications, API contracts, and database schemas will be detailed in subsequent documents.*
