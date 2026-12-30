# MTG Stock Checker

Inventory management for a Magic: The Gathering shop: a web app for the home
network, used from any desktop browser or tablet in the house, by several
people with their own logins and permissions.

This folder is a Cargo workspace plus the browser interface:

- [`core/`](core/) (`check_stock_core`): all logic and data access, no UI.
- [`server/`](server/) (`check_stock_server`): the web backend (axum). It
  embeds the built web UI, holds the database and runs the CLI commands
  (import, backups, accounts). See the [server README](server/README.md).
- [`web/`](web/): the browser interface (React + TypeScript). See the
  [web README](web/README.md).

It replaced an egui desktop app. The move happened on 2026-11-28, in place:
the server's database became the real one. The desktop app was then removed.
Its last release (v0.0.26) can still open a copy of the server database.

## Running

- **On the server:** the Docker image `ghcr.io/<owner>/check_stock_server`,
  pinned to a `v…` release, behind Caddy (HTTPS); see "Docker image" in the
  [server README](server/README.md).
- **Locally:** `./dev.sh` (needs Rust and Node.js 24) works on a copy in the
  gitignored `dev-data/` and asks for a password for your local login on the
  first start. Its data comes from the desktop app's last database, if it is
  still on this computer (`DESKTOP_DB`).

## Screens

The start page lists the screens a user may open and shows a
**since-last-visit digest**: copies sold (and revenue, with "View revenue and
costs"), new listings, bulk lots built, restock candidates, and how old the
last inventory import is, with a warning when it's stale. Reports show the
time of the data they use.

### Tools

- **Inventory import** (`/inventory-import`): upload the Cardmarket inventory
  export. Every import is checked first and you see what it would change.
  Nothing is written until you confirm it with the same file. An import
  that would count most of the stock as sold (usually a truncated or wrong
  file) needs the number of copies typed in, and more than 3× the usual
  sales gives a warning. A backup is taken before every import
  (`check_stock_server restore-inventory` puts one back).
- **Search** (`/search`): find cards in the stock by name, set or location,
  with each card's price history (trend sparkline, 7/30-day movement) from
  inventory_sync. **Discard** writes cards off as junk without counting them
  as sold. It takes a backup first and is refused when fewer copies are left
  than asked for. It gives a stock-update CSV with negative quantities to
  import into Cardmarket **before** the next inventory export. An export
  downloaded before that import still contains the cards, so the import
  check blocks it.
- **Stock Checker** (`/stock-checker`): match a pasted or uploaded wantslist
  or deck list against the stock (`quantity name` text plus the common
  deck-export formats: MTG Arena, MTGO, Moxfield, Archidekt, MTGGoldfish).
  It accepts no deck links. Output: picking list, invoice list, summary with
  a discount, and the stock-update CSV.
- **Picking** (`/picking`): a picking list in shelf order, saved per user
  (made on the PC, ticked on the phone).
- **Bulk lots** (`/bulk-lots`): bundle old, cheap singles into one Cardmarket
  lot such as "100 commons", "100 non-basic lands" or "100 tokens".
  1. **Choose cards:** start from a preset or set the rules (size, rarity,
     card type, basic lands, finish, condition, language, max price per
     card, minimum time in stock, copies per card name). The rules stay while
     the page is open. By default the lot comes from the most compact run of
     neighbouring bins that can fill it; "Shuffle again" moves to the next
     run that is about as compact (at most twice the walk), when there is
     one. In the other orders it draws a different mix: equally good cards
     are drawn at random, never by name. A
     funnel names the rule that limits a lot that comes up short. Card
     types come from Scryfall and are cached. **Tokens** need no Scryfall:
     the card type "Tokens" (or the preset "100 tokens") takes only real
     tokens, i.e. cards with Cardmarket's rarity "Token" and "Token" in the
     name, so no emblems or helper cards such as The Monarch. The rarity and
     basic-land choices do not apply to them. **Unlisted cards:** cards
     from a purchase lot that were never put into the inventory (e.g. 70
     tokens from L13) are added as a count per purchase lot; the stock then
     fills only the rest of the lot. A filter takes the stock from chosen
     purchase lots only, or from the stock without a purchase lot (`L0`).
     **Guaranteed hits:** a number of cards worth at least an amount, and
     at most another one if you set it. They are always the cheapest in that
     range and follow the rarities and all other rules except the max price
     per card; the page shows how many copies qualify. **Cardmarket check**
     (off by default): leaves out cards, hits included, whose current
     Cardmarket price (trend, foils by the foil trend) is above an amount.
     It needs the price tracker: without today's prices no lot is started
     and no card replaced with it. Cards without a price stay in and are
     counted.
  2. **Pick:** a picture list in shelf order. "Replace" swaps a card you
     can't find for the next match. Every pile is listed once; more copies
     of a pile already in the lot come in only when nothing else matches,
     and that card then asks to be picked again. Tokens whose Cardmarket
     id Scryfall does not know have no picture (most two-sided ones,
     "A // B").
  3. **Finish:** checks again that no other lot or discard took the copies,
     takes a backup, records the lot and keeps its TCG Powertools CSV
     (negative quantities) to download again. The suggested name counts the
     cards really in the lot (picked and unlisted ones).

  The lot price counts as that day's revenue, split evenly across its cards,
  unlisted ones included, each crediting its purchase lot (a stock card the
  lot in its location, an unlisted card the lot it was entered with). A lot
  of unlisted cards alone needs no picking and has no CSV. The cards never
  count as single sales.
  They become **pending removals**: the first inventory import that sees
  them gone takes them out without recording a sale, so the order of the
  Powertools import and the next inventory import doesn't matter. The
  history lists every lot, lets you correct its price, mark the removal as
  done or undo it. Undoing after an import took the copies needs that number
  typed in. The lot in progress is saved per user.
- **Repricing** (`/repricing`): reprice the whole stock by one shared,
  ordered ruleset. Each listing takes its price from the **first** enabled
  rule that matches.
  - **Conditions:** rarity, condition, language, foil, listed or market
    price range, name, set or location text, time in stock, days without a
    sale, copies sold in 30 days, copies in stock, market rising, falling
    or flat.
  - **Price:** a market column (foil-aware; alone or the higher or lower of
    two), the current price, a fixed price, or **keep** (protects the
    listing from later rules).
  - **Guardrails:** floors per rarity always win. Also: rounding, a dead
    band, stale market data skipped, and a review threshold.

  Editors change a draft of their own and **publish** it, with a revision
  check against someone else's changes. Ticks and hand prices are per user
  and belong to one import. The export always uses the published rules. It
  is refused when the rules, stock or market data changed since the review.
  It writes the new prices plus an `_undo.csv`. It is not known whether the
  Powertools price import also sets the stock, so the files carry the
  copies of the last import minus write-offs, and cards reserved for a bulk
  lot are held back. The last 20 exports stay downloadable.
- **Singles** (`/singles`): look up cards by set code and collector number
  (`hou120`, or `120` with a default set), with image and Cardmarket prices.
  The server caches Scryfall data and images, and the prices come from
  inventory_sync.
- **Buy helper** (`/buy-helper`): value a seller's card list for a purchase
  offer. Cards split into individually priced singles (by rarity and/or
  price) and bulk (flat rate per N cards), and you get a breakdown CSV.
  Text that could run as a spreadsheet formula gets a leading `'`. The card
  list is never stored; each user's rules are.
- **Bin moves** (`/bin-moves`): work through a move list bin by bin and
  download only the piles ticked as moved, for Cardmarket. Saved per user.
  After a newer import the list has to be made again before the CSV can be
  downloaded.
- **Precon EV** (`/precon-ev`): expected singles value of every Commander
  precon against its sealed price, independent of the stock.
  - **Valuation:** a bulk cutoff (cheaper copies are left out of EV) and a
    **Top 5** column (the five most expensive copies, regardless of the
    cutoff). Foils fall back to non-foil (flagged), and the sealed price
    uses Trend, Low or Average only. ⚠ marks a sealed price more than 25%
    below the cheapest offer.
  - **Sales signal:** "Foil premium only if sold" values an unsold foil at
    its non-foil price. **Liquid EV** weights cards by how often they sold
    in the last 14 days. Both use the tracker's daily snapshots (a day
    whose 1-day average moved had a sale).
  - **Loading:** the server loads the precons once for everyone, in the
    background, and the sales follow afterwards.
- **Sealed EV** (`/sealed-ev`): expected singles value of booster boxes,
  booster packs, bundles and prerelease kits released in the last three
  years, against their sealed price. Independent of the stock.
  - **Pack contents:** MTGJSON's booster data per set: which sheets a pack
    draws from, how many cards from each, and every card's odds (with its
    Cardmarket product id, so no name matching). Pack EV = the exact
    expectation over those odds. Boxes, bundles and kits add up their packs,
    plus promos that are always in the product and a bundle's land pack;
    dice, deck boxes and other extras are not valued.
  - **Valuation:** the precon EV's rules (bulk cutoff, foil only if sold,
    Liquid EV, ⚠ for a stale sealed price), plus **EV per pack**.
  - **Product page:** the cards that add most, every pack type with its
    sheets, and a simulation of 2,000 openings (unlucky / typical / lucky
    value and the chance to reach the sealed price; the same every time).
    The EV is an average: big hits pull it up, so most copies open below it.
  - **Loading:** the server loads everything once for everyone, in the
    background; the sales history follows. The first load downloads about
    170 MB from MTGJSON (product list and set files, cached afterwards).
    Products with a pack type MTGJSON has no booster data for say so
    ("pack contents missing").

### Reports

All read-only. Revenue, costs and margins are shown only to users with "View
revenue and costs": the server leaves them out of the answers and CSVs.

- **Restock** (`/restock`): sold-out variants ranked by how fast they sold
  (copies per week), with a lot column and a buy-list CSV. Discards and bulk
  lots never count as sales.
- **Price movers** (`/movers`): cards in stock whose market price rose or fell
  over 7 or 30 days: spikes to sell into, falling knives to liquidate.
- **Mispricing** (`/mispricing`): every listing against a market reference
  (condition-adjusted, foil-aware), with an action per row ("Raise now", "Cut
  now", "Hold", …), ranked by a priority score (impact, urgency, confidence),
  and listings that contradict each other (worse condition priced above
  better, foils below their non-foil, duplicates at different prices).
- **Bin analysis** (`/bins`): how full every bin is, which sparse bins can be
  emptied into fuller ones, and which variants are spread over several bins.
  Both make a move list (see Bin moves). It works on the file of the last
  import, because the database merges a variant's bins.
- **Stock analysis** (`/stock-analysis`): what is in stock, sales velocity,
  dead-stock aging, and the **lot breakdown** per purchase lot (revenue,
  remaining stock value, cost, margin, payback). Users who may edit lot costs
  click a cost to change it.

Market data for the reports and Repricing comes from inventory_sync once a
day for everyone.

### Admin

- **Users** (`/users`): create accounts and choose each person's
  permissions. Each permission's description is shown.
- **Audit log** (`/audit`): who did what and when (logins, imports, discards,
  bulk lots, lot costs, published rules, price exports, account changes).

## Data sources

- **Inventory:** the Cardmarket *inventory-report* CSV (comma-separated). It
  marks foils only in `finishType`; the legacy `isFoil` is read too. Condition
  values may be short codes (`NM`, `EX`, …) or the long form (`near_mint`, …).
  Columns an export omits default to empty.
- **Scryfall:** card data, images and card types (Bulk lots). Requests are
  spaced server-wide, and images come only from `cards.scryfall.io`.
- **inventory_sync** (the price tracker, `../inventory_sync/`): latest prices,
  price snapshots for movement, price history, the Commander precon
  catalog, and the prices of sealed products and their cards.
- **MTGJSON** (`https://mtgjson.com/api/v5`): precon decklists with
  Cardmarket product ids per card, the sealed-product index, and the set
  files with booster contents (Sealed EV).

## Product categories

Cardmarket exports **one inventory report per game/category**, e.g.
`inventory-report-Magic.csv` and `inventory-report-Generic.csv` (sleeves,
deck boxes and other accessories). Each file is complete only for its own
category, so every import is scoped to one:

- An import only inserts, updates and zeroes rows **within its own category**,
  so importing the Generic report leaves the Magic inventory untouched.
- The category is part of the article key, because Cardmarket product IDs are
  only unique within a category.
- The safety check measures only the category being imported.

The category comes from the file name (`inventory-report-<game id or name>`);
for a renamed file it is inferred from the rows (accessory rows carry no set,
collector number or rarity). Duplicate-download decorations
(`inventory-report-Magic (1).csv`) are ignored.

Card reports (Stock analysis, Mispricing, Price movers) read the `Magic`
category. Everything about **money rather than cards** spans all categories:
the lot breakdown (one acquisition cost covers the whole purchase, sleeves
included), restock recommendations and the start-page digest.

## Caches

The server keeps its caches in `<data folder>/cache/`:
- `images/`: card images;
- `card_types/`: type lines for Bulk lots, per printing, permanently (misses
  are retried after 30 days);
- `mtgjson_v1/`: complete precon decklists permanently, plus the sealed index
  (rebuilt weekly or when the tracker lists an unknown precon);
- `precon_sales/`: sales statistics for the day;
- `mtgjson_sealed_v1/`: Sealed EV: the product list (re-checked weekly) and a
  compact copy of each set file (booster sheets and cards, re-downloaded
  after 30 days, after 1 day while cards still lack a Cardmarket id, or with
  "Refresh MTGJSON data");
- `sealed_sales/`: Sealed EV sales statistics for the day.

Image files are only read or written for set codes and collector numbers made
of ASCII letters, digits and `-`.

## Development

```bash
./run_quality_checks.sh   # fmt, clippy, tests and builds for core and server, plus the web UI's checks
```

Run `cargo` commands from this folder: `cargo test` covers `core/` and
`server/`. The quality script also runs the web UI's checks (format, types,
lint, tests, build, `npm audit` with the reviewed exceptions in
`web/audit-exceptions.json`) when Node.js is installed. Core never picks a
file location itself: the server passes its data folder in.
