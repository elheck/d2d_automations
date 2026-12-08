# mtg_common

Shared library for the MTG business projects in this repo (`check_stock`,
`inventory_sync`). Holds everything that used to be copy-pasted between
projects: API types, HTTP clients, and caching primitives.

## Contents

| Module | Contents |
|--------|----------|
| `scryfall` | `ScryfallCard` (superset of fields used across projects), `ImageUris`, `CardFace`, `ScryfallPrices`, `PurchaseUris`, and fetch functions (`fetch_card`, `fetch_card_by_cardmarket_id`, `fetch_card_by_name`, `fetch_image`) |
| `cardmarket` | `PriceGuide` (lookup by product ID with `load`/`fetch`), `PriceGuideEntry`, `PriceGuideFile`, and `product_url(id)` — the Cardmarket page of any product id (`Products?idProduct=…`, the same link Scryfall/MTGJSON publish; singles and sealed) |
| `inventory_sync` | Wire types (`ApiResponse`, `LatestPrice`, `PriceSnapshot`, `PriceData`, …) shared between the `inventory_sync` server (serializes) and client apps (deserialize), the `InventorySyncClient` HTTP client (`health`, `search`, `latest_prices`, `price_history`, `price_snapshots` — chunks ids and dates to the server limits), and `PriceField`/`PriceFields` — the foil-aware selector for the 12 standard Cardmarket price columns, also implemented for `PriceGuideEntry` |
| `mtgjson` | `MtgjsonClient` (`deck_list`, `sealed_index`, `deck`) for MTGJSON precon data, compact cacheable types (`PreconDeck`, `DeckCard`, `SealedIndex`, `DeckRef`), and pure helpers (`build_sealed_index`, `resolve_decks`, `parse_deck`). Responses are size-capped while streaming; deck `fileName`s must pass `is_safe_deck_file_name` before use in a URL or path. `mtgjson::sealed` (Sealed EV): `sealed_catalog` (boxes, packs, bundles, prerelease kits with their contents, from `SetList.json`) and `set_file` (booster configs and cards of one set, at most 64 MB); set codes must pass `is_safe_set_code` (MTGJSON names Conflux `CON_.json`: `set_file_name`) |
| `file_cache` | `FileCache` — best-effort persistent byte cache backed by files in a directory; foundation for the projects' image caches |
| `net` | Shared by the servers (check_stock_server, inventory_sync): `TrustedProxies` / `IpRange` (the client's address from `X-Forwarded-For`, only believed from configured proxies; the rightmost entry that is not a proxy) and `HostAllowlist` (loopback plus configured names, against DNS rebinding) |
| `error` | `MtgError` / `MtgResult` — common error type; projects convert it into their own error types via `From` |

Also exports `USER_AGENT` (shared User-Agent header for all external API
requests) and `PRICE_GUIDE_URL`.

## Features

- `blocking` — enables blocking (non-async) variants of the HTTP clients
  (`scryfall::blocking::*`, `PriceGuide::fetch_blocking`,
  `InventorySyncClient::*_blocking`, `MtgjsonClient::*_blocking`) for code
  that calls APIs from worker threads without an async runtime.
  `check_stock_core` enables this (its loaders, written for the retired
  desktop app, run on the server's blocking threads); `inventory_sync` uses
  the async variants.

## Async vs blocking

All client logic is written once; the blocking variants are thin
`reqwest::blocking` counterparts of the async functions. When adding a new
endpoint, implement the async version and add a blocking wrapper only if a
GUI project needs it.

## Development

```bash
./run_quality_checks.sh   # fmt, clippy, tests, build (all features)
```
