// Sealed EV ranking: booster boxes, packs, bundles and prerelease kits of
// the last three years by the expected value of their singles against the
// sealed price. The data is loaded once on the server for everyone ("Load
// sealed products"); the settings here only change the calculation and are
// saved for the user.

import { Link } from "@tanstack/react-router";
import { useState } from "react";
import {
  saveSealedSettingsOnExit,
  useSaveSealedSettings,
  useSealedRanking,
  useSealedSettings,
  useSealedStatus,
  useStartSealedLoad,
} from "../api/queries";
import type { SealedRankingRow, SealedSettings, SealedSettingsView, SealedStatusView } from "../api/types";
import { ErrorMessage } from "../components/ErrorMessage";
import { JobProgress } from "../components/JobProgress";
import { formatEuro } from "../format";
import { useAutoSave } from "../useAutoSave";
import { useDebounced } from "../useDebounced";
import { parseDecimal } from "./buyHelper";
import { coverageText, formatRatio, lowCoverage, nextSort, PRICE_COLUMNS, ratioTone, SEALED_COLUMNS } from "./preconEv";
import { KIND_FILTERS, kindText, SEALED_RANKING_COLUMNS } from "./sealedEv";

export function SealedEvPage() {
  const settings = useSealedSettings();
  const status = useSealedStatus();
  return (
    <section className="page page--wide">
      <h1>Sealed EV</h1>
      <ErrorMessage error={settings.error ?? status.error} />
      {(settings.isPending || status.isPending) && <p className="loading">Loading…</p>}
      {status.data && <LoadPanel status={status.data} />}
      {settings.data && status.data && <Ranking initial={settings.data} status={status.data} />}
    </section>
  );
}

function LoadPanel({ status }: { status: SealedStatusView }) {
  const start = useStartSealedLoad();
  if (!status.configured) {
    return (
      <p className="error" role="alert">
        No price tracker is configured on the server, so nothing can be loaded. Start the server with
        --inventory-sync-url.
      </p>
    );
  }
  const loading = status.load.state === "running";
  const busy = loading || start.isPending;
  const info = status.loaded;
  return (
    <div className="panel precon-load">
      <div className="precon-load__actions">
        <button
          type="button"
          className="button button--primary"
          disabled={busy}
          onClick={() => start.mutate({ refresh_mtgjson: false })}
        >
          {info ? "Reload" : "Load sealed products"}
        </button>
        <button
          type="button"
          className="button"
          disabled={busy}
          title="Download MTGJSON's product list and every set file again (about 170 MB). Happens on its own: the product list weekly, set files monthly (daily while cards lack a Cardmarket id)."
          onClick={() => start.mutate({ refresh_mtgjson: true })}
        >
          Refresh MTGJSON data
        </button>
        <JobProgress status={status.load} />
        <JobProgress status={status.sales} />
      </div>
      <ErrorMessage error={start.error} />
      {status.load.state === "failed" && (
        <p className="error" role="alert">
          {status.load.error}
        </p>
      )}
      {info ? (
        <>
          <p className="muted">
            {info.products} products released since {info.since} · {info.valued} with an EV · {info.set_files} MTGJSON
            set files · product list {info.catalog_version ?? "?"} from {info.catalog_date ?? "?"} · loaded{" "}
            {new Date(info.loaded_at).toLocaleString()}
          </p>
          {info.catalog_stale && (
            <p className="warning">
              MTGJSON was unreachable: the cached product list is used, so the newest products may be missing.
            </p>
          )}
          {info.missing_sets > 0 && (
            <p className="warning">
              {info.missing_sets} set {info.missing_sets === 1 ? "file" : "files"} could not be loaded: products with
              those packs have no EV (see their notes).
            </p>
          )}
          {info.stale_sets > 0 && (
            <p className="warning">
              {info.stale_sets} set {info.stale_sets === 1 ? "file is" : "files are"} an older copy (MTGJSON was
              unreachable).
            </p>
          )}
          {status.sales.state === "running" && (
            <p className="muted">
              The sales history is loading in the background; the foil check and Liquid EV apply when it is in (the
              first load of the day takes longest).
            </p>
          )}
          {info.sales_error && (
            <p className="warning">{info.sales_error} The foil sales check and Liquid EV are not available.</p>
          )}
        </>
      ) : (
        !loading && (
          <p className="muted">
            Nothing loaded yet. The first load downloads about 170 MB from MTGJSON (the product list and the set files
            of the last three years, cached afterwards) and today&apos;s prices from the price tracker; it takes a few
            minutes. Everyone using this page shares the result.
          </p>
        )
      )}
    </div>
  );
}

function Ranking({ initial, status }: { initial: SealedSettingsView; status: SealedStatusView }) {
  const [settings, setSettings] = useState<SealedSettings>(initial.settings);
  const [cutoffText, setCutoffText] = useState(String(initial.settings.cutoff));
  const [filter, setFilter] = useState("");
  const { mutate: save } = useSaveSealedSettings();

  const cutoff = parseDecimal(cutoffText);
  const cutoffOk = cutoff !== null && cutoff <= 100;
  const effective = cutoffOk ? { ...settings, cutoff } : null;
  useAutoSave(effective, initial.settings, save, saveSealedSettingsOnExit);
  const querySettings = useDebounced(effective, 250);
  const queryFilter = useDebounced(filter.trim(), 250);
  const version = status.loaded?.version ?? null;
  const ranking = useSealedRanking(querySettings, queryFilter, version);

  function update(changes: Partial<SealedSettings>) {
    setSettings((current) => ({ ...current, ...changes }));
  }

  return (
    <>
      <div className="panel precon-controls">
        <label className="inline-field">
          <span>Kind</span>
          <select value={settings.kind} onChange={(e) => update({ kind: e.target.value as SealedSettings["kind"] })}>
            {KIND_FILTERS.map((k) => (
              <option key={k.value} value={k.value}>
                {k.label}
              </option>
            ))}
          </select>
        </label>
        <label className="inline-field">
          <span>Card price</span>
          <select value={settings.field} onChange={(e) => update({ field: e.target.value as SealedSettings["field"] })}>
            {PRICE_COLUMNS.map((c) => (
              <option key={c.value} value={c.value}>
                {c.label}
              </option>
            ))}
          </select>
        </label>
        <label
          className="inline-field"
          title="Cardmarket publishes only Trend, Low (cheapest offer) and Average for sealed products."
        >
          <span>Sealed price</span>
          <select
            value={settings.sealed_field}
            onChange={(e) => update({ sealed_field: e.target.value as SealedSettings["sealed_field"] })}
          >
            {SEALED_COLUMNS.map((c) => (
              <option key={c.value} value={c.value}>
                {c.label}
              </option>
            ))}
          </select>
        </label>
        <span className="inline-field">
          <label htmlFor="sealed-cutoff">Bulk cutoff (€)</label>
          <input
            id="sealed-cutoff"
            className="number-field__input"
            value={cutoffText}
            inputMode="decimal"
            maxLength={8}
            aria-invalid={!cutoffOk}
            title="Cards cheaper than this are left out of EV: they rarely sell."
            onChange={(e) => setCutoffText(e.target.value)}
          />
        </span>
        <label
          className="checkbox"
          title="Value a foil at its non-foil price unless the foil sold in the last 49 days. Removes foil premiums nobody pays."
        >
          <input
            type="checkbox"
            checked={settings.foil_needs_sales}
            onChange={(e) => update({ foil_needs_sales: e.target.checked })}
          />
          <span>Foil premium only if sold</span>
        </label>
        <span className="inline-field">
          <label htmlFor="sealed-filter">Filter</label>
          <input
            id="sealed-filter"
            className="text-input"
            value={filter}
            placeholder="product, set or set code"
            maxLength={100}
            onChange={(e) => setFilter(e.target.value)}
          />
        </span>
        <label className="checkbox">
          <input
            type="checkbox"
            checked={settings.hide_unvalued}
            onChange={(e) => update({ hide_unvalued: e.target.checked })}
          />
          <span>Hide products without EV</span>
        </label>
        {!cutoffOk && (
          <p className="error" role="alert">
            Enter a cutoff from 0 to 100.
          </p>
        )}
      </div>

      <details className="explain">
        <summary>How the values are calculated</summary>
        <p>
          EV = the expected value of the singles in one product. A pack&apos;s contents come from MTGJSON&apos;s booster
          data (which sheets a pack draws from, how many cards from each, and the odds of every card); each card is
          priced at the chosen card price and counted if at or above the bulk cutoff. Boxes, bundles and kits add up
          their packs, plus promo cards that are always included and the land packs of bundles; dice, deck boxes and
          other extras are not valued. Liquid EV = EV with each card weighted by how often it sold over the last 14 days
          (full weight from a sale on half of the days). EV is an average: big hits pull it up, so most products open
          below it — the product page shows the simulated spread. Products of the last three years; ⚠ = the sealed price
          is more than 25% below the cheapest offer (thin market, the ratio is overstated).
        </p>
      </details>

      <ErrorMessage error={ranking.error} />
      {ranking.data && (
        <>
          <p className="muted">
            {ranking.data.rows.length === ranking.data.total
              ? `${ranking.data.total} products · ${ranking.data.valued} with an EV`
              : `${ranking.data.rows.length} of ${ranking.data.total} products shown`}
          </p>
          <div className={ranking.isFetching ? "table-wrap updating" : "table-wrap"}>
            <table className="table precon-table">
              <thead>
                <tr>
                  {SEALED_RANKING_COLUMNS.map((column) => {
                    const active = column.sort === settings.sort;
                    const sortKey = column.sort;
                    return (
                      <th
                        key={column.label}
                        scope="col"
                        className={column.numeric ? "num" : undefined}
                        aria-sort={active ? (settings.desc ? "descending" : "ascending") : undefined}
                      >
                        {sortKey ? (
                          <button
                            type="button"
                            className="sort-button"
                            onClick={() => update(nextSort({ sort: settings.sort, desc: settings.desc }, sortKey))}
                          >
                            {column.label}
                            <span aria-hidden="true">{active ? (settings.desc ? " ⏷" : " ⏶") : ""}</span>
                          </button>
                        ) : (
                          column.label
                        )}
                      </th>
                    );
                  })}
                </tr>
              </thead>
              <tbody>
                {ranking.data.rows.map((row) => (
                  <RankingLine key={row.id_product} row={row} />
                ))}
              </tbody>
            </table>
          </div>
        </>
      )}
    </>
  );
}

function RankingLine({ row }: { row: SealedRankingRow }) {
  const tone = ratioTone(row);
  const ready = row.state === "ready";
  return (
    <tr className={ready ? undefined : "row--muted"}>
      <td>
        <Link to="/sealed-ev/$id" params={{ id: String(row.id_product) }}>
          {row.name}
        </Link>
      </td>
      <td className="nowrap">{kindText(row.kind, row.subtype)}</td>
      <td title={row.set_code}>{row.set_name || row.set_code}</td>
      <td className="nowrap">{row.release_date ?? "—"}</td>
      <td className="num">{formatEuro(row.sealed_price)}</td>
      <td className="num">{formatEuro(row.ev?.ev ?? null)}</td>
      <td
        className={`num ratio ratio--${tone}`}
        title={
          tone === "stale" && row.stale_sealed !== null
            ? `Nobody sells near the sealed price used; the cheapest offer is ${formatEuro(row.stale_sealed)}. The ratio is overstated.`
            : undefined
        }
      >
        {formatRatio(row.ratio)}
        {tone === "stale" && " ⚠"}
      </td>
      <td className="num">{formatEuro(row.ev?.liquid ?? null)}</td>
      <td className="num">{formatEuro(row.ev?.per_pack ?? null)}</td>
      <td className={lowCoverage(row.ev) ? "num warning-text" : "num"}>{coverageText(row.ev)}</td>
      <td className="details" title={row.note_detail ?? undefined}>
        {row.note}
      </td>
    </tr>
  );
}
