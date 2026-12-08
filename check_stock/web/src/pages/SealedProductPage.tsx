// One sealed product: its value figures, the simulated spread of what one
// copy opens to, every pack type with its sheets, the cards that add most,
// promos, land packs and extras. Uses the settings saved on the ranking page.

import { Link, useParams } from "@tanstack/react-router";
import type { ReactNode } from "react";
import { useSealedProduct, useSealedSettings, useSealedStatus } from "../api/queries";
import type { PackDetail, SealedProductDetail, TopCardLine, ValueSpreadView } from "../api/types";
import { ErrorMessage } from "../components/ErrorMessage";
import { formatEuro } from "../format";
import {
  columnLabel,
  coverageText,
  formatRatio,
  isCardmarketUrl,
  productId,
  ratioTone,
  soldText,
  soldTitle,
} from "./preconEv";
import { boosterLabel, formatExpected, formatShare, kindText, sheetLabel } from "./sealedEv";

export function SealedProductPage() {
  const params = useParams({ strict: false }) as { id?: string };
  const id = productId(params.id);
  const settings = useSealedSettings();
  const status = useSealedStatus();
  const version = status.data?.loaded?.version ?? null;
  const current = settings.data?.settings ?? null;
  const product = useSealedProduct(id ?? 0, id === null ? null : current, version);

  return (
    <section className="page page--wide">
      <p>
        <Link to="/sealed-ev">⏴ Back to the ranking</Link>
      </p>
      {id === null && <p className="error">This is not a sealed product address.</p>}
      <ErrorMessage error={settings.error ?? status.error} />
      {status.data && !status.data.loaded && (
        <p className="muted">
          The sealed products are not loaded yet. <Link to="/sealed-ev">Load them on the ranking page.</Link>
        </p>
      )}
      <ErrorMessage error={product.error} />
      {product.isPending && version !== null && id !== null && <p className="loading">Loading…</p>}
      {product.data && current && (
        <>
          <Header detail={product.data} />
          <p className="muted">
            Card price {columnLabel(current.field)} · sealed {columnLabel(current.sealed_field)} · bulk cutoff{" "}
            {formatEuro(current.cutoff)} · foil premium {current.foil_needs_sales ? "only if sold" : "always"} (change
            on the ranking page)
          </p>
          {product.data.row.state !== "ready" ? (
            <p className="warning" title={product.data.row.note_detail ?? undefined}>
              {product.data.row.note}
              {product.data.row.note_detail && ` (${product.data.row.note_detail})`}
            </p>
          ) : (
            <>
              <Kpis detail={product.data} cutoff={current.cutoff} />
              {product.data.row.note && <p className="muted">{product.data.row.note}</p>}
              {product.data.spread && <Spread spread={product.data.spread} sealed={product.data.row.sealed_price} />}
              <h2>Cards that add most</h2>
              <TopTable cards={product.data.top} />
              {product.data.packs.map((pack) => (
                <PackSection key={`${pack.set_code}-${pack.booster}`} pack={pack} />
              ))}
              <Contents detail={product.data} />
            </>
          )}
        </>
      )}
    </section>
  );
}

function Header({ detail }: { detail: SealedProductDetail }) {
  const row = detail.row;
  return (
    <>
      <h1>{row.name}</h1>
      <p className="muted">
        {kindText(row.kind, row.subtype)} · {row.set_name || row.set_code} ({row.set_code}) · released{" "}
        {row.release_date ?? "—"} · Cardmarket #{row.id_product}
      </p>
    </>
  );
}

function Kpi({ label, children, tone }: { label: string; children: ReactNode; tone?: string }) {
  return (
    <div className={tone ? `kpi kpi--${tone}` : "kpi"}>
      <span className="kpi__label">{label}</span>
      <span className="kpi__value">{children}</span>
    </div>
  );
}

function Kpis({ detail, cutoff }: { detail: SealedProductDetail; cutoff: number }) {
  const row = detail.row;
  const ev = row.ev;
  if (!ev) return null;
  return (
    <div className="kpis">
      <Kpi label="Sealed" tone="sealed">
        {isCardmarketUrl(row.cardmarket_url) ? (
          <a href={row.cardmarket_url} target="_blank" rel="noopener noreferrer">
            {formatEuro(row.sealed_price)}
          </a>
        ) : (
          formatEuro(row.sealed_price)
        )}
      </Kpi>
      <Kpi label={`EV (≥ ${formatEuro(cutoff)})`} tone="ev">
        {formatEuro(ev.ev)}
      </Kpi>
      <Kpi label="Cheapest offer" tone={row.stale_sealed !== null ? "warning" : undefined}>
        {formatEuro(row.sealed_low)}
      </Kpi>
      <Kpi label="EV/Sealed" tone={ratioTone(row) === "good" ? "good" : undefined}>
        {formatRatio(row.ratio)}
        {ratioTone(row) === "stale" && " ⚠"}
      </Kpi>
      <Kpi label="Liquid EV">{formatEuro(ev.liquid)}</Kpi>
      {ev.packs > 0 && <Kpi label={`EV per pack (${ev.packs} packs)`}>{formatEuro(ev.per_pack)}</Kpi>}
      <Kpi label="Gross (no cutoff)">{formatEuro(ev.gross)}</Kpi>
      <Kpi label="Priced cards">{coverageText(ev)}</Kpi>
      <Kpi label="Cards counted in EV">
        {formatExpected(Math.round(ev.counted * 100) / 100)} of {formatExpected(Math.round(ev.copies * 100) / 100)}
      </Kpi>
    </div>
  );
}

function Spread({ spread, sealed }: { spread: ValueSpreadView; sealed: number | null }) {
  return (
    <>
      <h2>What one copy opens to</h2>
      <div className="kpis">
        <Kpi label="Unlucky (1 in 10 below)">{formatEuro(spread.p10)}</Kpi>
        <Kpi label="Typical (median)" tone="ev">
          {formatEuro(spread.median)}
        </Kpi>
        <Kpi label="Lucky (1 in 10 above)">{formatEuro(spread.p90)}</Kpi>
        {sealed !== null && (
          <Kpi label="Chance to reach the sealed price">{formatShare(spread.chance_at_least_sealed)}</Kpi>
        )}
      </div>
      <p className="muted small">
        {spread.samples.toLocaleString("en-US")} simulated openings with the cutoff applied (the same every time). The
        EV is their average; a median below it means a few big hits carry the value.
      </p>
    </>
  );
}

function CardName({ card }: { card: Pick<TopCardLine, "name" | "foil" | "cardmarket_url"> }) {
  const name = (
    <>
      {card.name}
      {card.foil && (
        <span className="foil" title="Foil">
          {" "}
          ✦
        </span>
      )}
    </>
  );
  return isCardmarketUrl(card.cardmarket_url) ? (
    <a href={card.cardmarket_url} target="_blank" rel="noopener noreferrer">
      {name}
    </a>
  ) : (
    name
  );
}

function TopTable({ cards }: { cards: TopCardLine[] }) {
  if (cards.length === 0) return <p className="muted">No cards.</p>;
  return (
    <div className="table-wrap">
      <table className="table precon-cards">
        <thead>
          <tr>
            <th scope="col" className="num">
              #
            </th>
            <th scope="col">Card</th>
            <th scope="col">Set #</th>
            <th scope="col">Rarity</th>
            <th scope="col" className="num" title="Expected copies per product">
              Copies
            </th>
            <th scope="col" className="num">
              Unit
            </th>
            <th scope="col" className="num" title="Expected copies × price, if at or above the cutoff">
              Adds
            </th>
            <th scope="col">Sold</th>
            <th scope="col">Note</th>
          </tr>
        </thead>
        <tbody>
          {cards.map((card) => (
            <tr key={`${card.rank}-${card.name}`} className={card.counted ? undefined : "row--muted"}>
              <td className="num">{card.rank}</td>
              <td>
                <CardName card={card} />
                {card.fixed && <span className="muted"> (always included)</span>}
              </td>
              <td className="nowrap">
                {card.set_code.toUpperCase()} #{card.number}
              </td>
              <td>{card.rarity ?? "—"}</td>
              <td className="num">{formatExpected(card.expected)}</td>
              <td className="num">
                {formatEuro(card.unit)}
                {card.foil_fallback && <span title="No foil sale lately: valued at the non-foil price"> ⁱ</span>}
              </td>
              <td className="num">{formatEuro(card.value)}</td>
              <td className="nowrap" title={soldTitle(card)}>
                {soldText(card)}
              </td>
              <td className="details">{card.note}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function PackSection({ pack }: { pack: PackDetail }) {
  return (
    <section>
      <h2>
        {pack.count} × {boosterLabel(pack.booster, pack.name)} ({pack.set_code}): EV {formatEuro(pack.ev)} per pack
      </h2>
      <p className="muted">
        {formatExpected(Math.round(pack.cards * 100) / 100)} cards per pack · gross {formatEuro(pack.gross)}
        {pack.liquid !== null && ` · liquid ${formatEuro(pack.liquid)}`}
      </p>
      <div className="table-wrap">
        <table className="table precon-cards">
          <thead>
            <tr>
              <th scope="col">Sheet</th>
              <th scope="col" className="num">
                Cards on it
              </th>
              <th scope="col" className="num" title="Cards per pack from this sheet, on average">
                Per pack
              </th>
              <th scope="col" className="num" title="Expected value of one card from this sheet">
                EV per card
              </th>
              <th scope="col" className="num">
                EV per pack
              </th>
              <th scope="col" className="num">
                Priced
              </th>
            </tr>
          </thead>
          <tbody>
            {pack.sheets.map((sheet) => (
              <tr key={sheet.name}>
                <td>
                  {sheetLabel(sheet.name)}
                  {sheet.foil && (
                    <span className="foil" title="Foil">
                      {" "}
                      ✦
                    </span>
                  )}
                </td>
                <td className="num">{sheet.cards}</td>
                <td className="num">{formatExpected(sheet.picks)}</td>
                <td className="num">{formatEuro(sheet.ev_per_pick)}</td>
                <td className="num">{formatEuro(sheet.ev_per_pack)}</td>
                <td className={sheet.coverage < 0.95 ? "num warning-text" : "num"}>{formatShare(sheet.coverage)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </section>
  );
}

function Contents({ detail }: { detail: SealedProductDetail }) {
  const { promos, land_packs: landPacks, extras } = detail;
  if (promos.length === 0 && landPacks.length === 0 && extras.length === 0) return null;
  return (
    <>
      <h2>Also in the product</h2>
      {promos.length > 0 && (
        <div className="table-wrap">
          <table className="table precon-cards">
            <thead>
              <tr>
                <th scope="col">Promo card</th>
                <th scope="col">Set #</th>
                <th scope="col" className="num">
                  Qty
                </th>
                <th scope="col" className="num">
                  Unit
                </th>
                <th scope="col" className="num">
                  Line
                </th>
                <th scope="col">Note</th>
              </tr>
            </thead>
            <tbody>
              {promos.map((promo) => (
                <tr
                  key={`${promo.set_code}-${promo.number}-${promo.foil}`}
                  className={promo.counted ? undefined : "row--muted"}
                >
                  <td>
                    <CardName card={promo} />
                  </td>
                  <td className="nowrap">
                    {promo.set_code.toUpperCase()} #{promo.number}
                  </td>
                  <td className="num">×{promo.count}</td>
                  <td className="num">{formatEuro(promo.unit)}</td>
                  <td className="num">{formatEuro(promo.line)}</td>
                  <td className="details">{promo.note}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {landPacks.length > 0 && (
        <ul>
          {landPacks.map((deck) => (
            <li key={deck.name}>
              {deck.count > 1 && `${deck.count} × `}
              {deck.name}:{" "}
              {deck.ev === null ? (
                <span className="warning-text">decklist not available, not valued</span>
              ) : (
                `EV ${formatEuro(deck.ev)} (${deck.copies} cards)`
              )}
            </li>
          ))}
        </ul>
      )}
      {extras.length > 0 && (
        <p className="muted">
          Not valued: {extras.map((e) => (e.count > 1 ? `${e.count} × ${e.name}` : e.name)).join(", ")}
        </p>
      )}
    </>
  );
}
