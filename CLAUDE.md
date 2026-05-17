# LinkedIn Agent — Claude Code project guide

This file auto-loads into every Claude Code session in this repo. Keep it short. It is an **index and ruleset**, not a spec.

---

## Spec-first workflow

This project is spec-driven. Three documents describe intent:

| Spec | Path | Status | Purpose |
|---|---|---|---|
| Architecture | `docs/architecture-spec.md` | exists | High-level system design, technology choices, module boundaries |
| Product | `docs/product-spec.md` | exists | Target users, outcomes, feature scope, MVP demo flow |
| Tech | `docs/tech-spec.md` | exists | Concrete module contracts, API shapes, DB schema, task lifecycle, config |

### Before making changes

1. **Read the relevant spec section first.** Prefer reading a spec section over scanning code. The specs are the source of truth for *intent*; the code is the source of truth for *current state*.
2. If the user's request is ambiguous, resolve it against the specs before asking. If the specs are silent, ask.
3. If a spec section conflicts with the code, surface the conflict — don't silently pick one.

### After making changes

If a code change alters behavior described in a spec, **update the spec in the same change**. Specs that drift from the code are worse than no specs.

- Architectural change (new module, new tech, new boundary) → update `docs/architecture-spec.md`
- User-visible behavior or scope change → update `docs/product-spec.md`
- New/changed API contract, schema, or module interface → update `docs/tech-spec.md`

Update is part of the task, not a follow-up. Mention the spec edit in the same commit message.

---

## Repository layout

Planned structure (from `docs/architecture-spec.md` §5):

```
core/       Rust — shared automation core (CDP, scheduler, scraper, db, update, inference, server)
mac/        Swift — SwiftUI macOS shell
windows/    C# — WinUI 3 Windows shell
web/        TypeScript — React web shell
chromium/   Chromium build scripts + version pins
ci/         Build, sign, release pipelines
docs/       Specs (architecture, product, tech)
```

Most directories do not exist yet — the project is pre-implementation.

When a subtree grows non-trivial, add a per-directory `CLAUDE.md` (e.g. `core/CLAUDE.md`) with subtree-specific conventions. That file will auto-load only when Claude is working in that subtree.

---

## Working conventions

- **Don't restate specs in code comments.** If a reader needs the *why*, they should read the spec.
- **Don't fork intent across docs.** Each fact lives in exactly one spec; the others link to it.
- **Open decisions** (architecture-spec §13) are unresolved. Don't pick an answer in code without flagging it.
- **Out-of-scope items** (architecture-spec §12) should be refused or deferred, not silently implemented.

---

## Pointers

- Architecture: [`docs/architecture-spec.md`](docs/architecture-spec.md)
- Product / MVP demo flow: [`docs/product-spec.md`](docs/product-spec.md)
- Tech contracts (API, schema, lifecycle): [`docs/tech-spec.md`](docs/tech-spec.md)
- Open architectural decisions: architecture-spec §13
- Explicit non-goals: architecture-spec §12, product-spec §6
