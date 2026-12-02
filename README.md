# d2d_automations

[![Rust CI](https://github.com/elheck/d2d_automations/workflows/Rust%20CI/badge.svg)](https://github.com/elheck/d2d_automations/actions/workflows/rust.yml)
[![Release](https://github.com/elheck/d2d_automations/workflows/Release/badge.svg)](https://github.com/elheck/d2d_automations/actions/workflows/release.yml)

Rust monorepo for Magic: The Gathering business operations.

## Projects

| Project | Type | Description |
|---------|------|-------------|
| [check_stock](check_stock/) | Web app for the home network: [core library](check_stock/core/) + [web server](check_stock/server/) (Docker image) + [web UI](check_stock/web/); the egui desktop app was retired after the move to the server (2026-11-28) | Stock checker, analysis, picking, repricing, precon EV, bulk lots |
| [accounting](accounting/) | egui desktop app | Cardmarket CSV & CardTrader reports → SevDesk invoicing |
| [inventory_sync](inventory_sync/) | REST API server | CSV → SQLite with price tracking & web UI |
| [mtg_common](mtg_common/) | shared library | Shared types, API clients (Cardmarket, Scryfall, inventory_sync, MTGJSON), file cache, network helpers for the servers, errors |

## Quick Start

```bash
cd <project>
cargo run            # accounting (desktop app)
cargo run -- --web-port 3000  # inventory_sync server
./dev.sh             # check_stock: server + web UI on a local copy (in check_stock/)
```

`accounting` requires `SEVDESK_API` env var.

## Development

```bash
cd <project>
./run_quality_checks.sh  # fmt, clippy, tests, build, audit
```

`./run_quality_checks.sh` in the repo root runs every project's checks plus
`./check_release_targets.sh`.

### Release platforms (Windows)

accounting is also released for Windows, and some compile errors only happen
there (e.g. a dependency's Windows-only code). check_stock runs only on Linux
(Docker) since its desktop app was retired. Three ways to catch them before
tagging a release:

- **Locally**: `./check_release_targets.sh [project]` runs `cargo check` for
  the release targets from Linux (installs the Rust targets on first use).
  Crates with C code (`ring`, bundled SQLite) need the platform SDK and are
  skipped together with everything depending on them; the rest, including the
  platform-specific GUI code, is checked.
- **Every push / PR**: the `release_targets` job of the Rust CI workflow builds
  and tests accounting on Windows, with the same command as the release
  workflow.
- **The full release pipeline on demand**: run the *Release* workflow manually
  (Actions → Release → Run workflow, or `gh workflow run release.yml --ref <branch>`).
  It builds everything without publishing; uploads only happen for `v*` tags.

