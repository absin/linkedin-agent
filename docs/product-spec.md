# LinkedIn Agent — Product Specification

**Version:** 0.1 (MVP demo)
**Status:** Draft
**Related:** [`architecture-spec.md`](architecture-spec.md), [`tech-spec.md`](tech-spec.md)

This document describes **what** the product does and **who** for. It complements `architecture-spec.md` (how it's built) and `tech-spec.md` (concrete contracts and schemas).

---

## 1. Vision

A LinkedIn outreach automation tool that behaves like a careful human assistant — sending connection requests, follow-ups, and endorsements on the user's behalf, within human-plausible volume and timing. Available as a desktop app (Mac/Windows) for users who want their automation to stay on their own machine, and as a hosted SaaS for users who want it always-on.

---

## 2. Target users

- **Primary**: Founders, salespeople, and recruiters running their own outbound, currently doing it manually or via spreadsheets.
- **Secondary**: Agencies running outreach on behalf of clients (eventually — multi-seat support is post-MVP).

What unites them: they know LinkedIn's value, find the manual workflow tedious, but don't want to risk account suspension by using obviously-automated tools.

---

## 3. Core concepts

The product is built around three first-class objects:

| Concept | Definition |
|---|---|
| **User** | A signed-up account on our app. Has email + password. Owns accounts and tasks. |
| **Account** | A linked external login (LinkedIn for now; Apollo, Salesforce etc. in future). One user can have multiple accounts of the same kind. Each account has its own persisted Chromium `user-data-dir`, so it logs in once and stays logged in. |
| **Task** | A unit of automation work the user wants performed on a specific account. Has a kind (e.g. `SendConnectionRequest`), an input payload, and a lifecycle (created → queued → running → done \| failed \| blocked). |

**Why "account" not "connection":** the word "connection" is overloaded on LinkedIn (it's the platform's term for a person you've connected with). We reserve "connection request" for the LinkedIn action and use "account" for the integration linkage.

---

## 4. MVP demo scope

The first runnable slice of the product is a server-mode binary exercised via HTTP (no React client yet). It must support this end-to-end flow:

1. **User signs up** — POST email + password → user record created.
2. **User logs in** — gets a JWT.
3. **User adds a LinkedIn account** — submits LinkedIn email + password. The core launches a Chromium process with a unique `user-data-dir`, types the credentials via CDP, and watches for successful login.
   - On success: account marked `active`. Cookie persists in the `user-data-dir`.
   - On a challenge (MFA, CAPTCHA, unusual-login): account marked `needs_review`; the headed Chromium window stays open so the user can complete login manually (single-machine dev assumption). After manual completion, the user re-triggers verification and the account flips to `active`.
4. **User creates a task** — picks an `active` account, supplies a target LinkedIn profile URL and an optional invite message. Task record created with status `created`.
5. **User starts the task** — task transitions through `queued` → `running`. The executor opens Chromium against the account's `user-data-dir`, navigates to the profile, clicks Connect, enters the message, sends. Task transitions to `done` on success or `failed` / `blocked` with a reason.
6. **User reads task status** — GET on the task returns current state and any logged events.

That is the entire demo. No campaigns, no batching, no SLM, no follow-up sequences yet.

---

## 5. User stories (MVP)

- *As a new user*, I can create an account on the app so my work is private to me.
- *As a logged-in user*, I can link my LinkedIn login once and not be prompted again.
- *As a logged-in user*, if my LinkedIn login hits a challenge, I can complete it manually and the system picks up where it left off.
- *As a logged-in user*, I can ask the agent to send a connection request to a specific person, with my own personalised message.
- *As a logged-in user*, I can see the live status of a task I queued.

---

## 6. Out of scope for the MVP

Mirrors `architecture-spec.md` §12 but adds MVP-specific exclusions:

- React web client (back-end API only for MVP — interact via curl/Postman)
- Desktop shells (Mac, Windows) — server-mode binary only
- SLM-assisted agentic mode (§6.3 of architecture spec)
- Lead scraping
- Follow-up sequences, endorsements, profile visit campaigns
- Daily rate limits (the human-simulation layer is single-task-aware only)
- LinkedIn Sales Navigator
- Multi-account orchestration (one user can register multiple accounts but the executor handles one task at a time)
- Multi-tenant isolation hardening (single-user assumed in dev)

---

## 7. Open product questions

| Question | Notes |
|---|---|
| Should `SendConnectionRequest` accept a profile URL, a search query, or a CSV? | MVP: URL only. Search-based and CSV-based variants will be separate task kinds later. |
| When a task is `blocked`, what's the resolution UX? | MVP: user reads the reason via `GET /tasks/:id` and either retries or abandons. No interactive review UI yet. |
| Should we expose a "dry run" mode for tasks? | Useful for trust — agent visits the profile and reports what it would do without acting. Not in MVP. |
| Should account verification be re-runnable from the API? | MVP: yes — `POST /accounts/:id/verify` re-triggers the login check, useful after manual challenge resolution. |

---

## 8. Success criteria for the MVP demo

The demo is considered complete when, on a fresh checkout:

1. `./ci/setup-chromium.sh` downloads a pinned Chrome for Testing build.
2. `cargo run -- --mode=server` starts the server, applies migrations, and listens on the configured port.
3. The seven HTTP calls above (signup → login → add account → verify → create task → start task → read status) succeed against a real LinkedIn account, ending with one new pending connection request visible on the target profile.

Test target accounts are throwaway — we do not run this against the team's real LinkedIn profiles.
