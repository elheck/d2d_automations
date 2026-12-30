// Rules and texts of the Bulk Lots page (tested without rendering).

import type {
  CardTypeKey,
  FoilKey,
  LotLine,
  LotStatus,
  OrderKey,
  RarityKey,
  SpecView,
  UnlistedLine,
} from "../api/types";
import type { NumberRules } from "./repricing";

export const RARITIES: { key: RarityKey; label: string }[] = [
  { key: "common", label: "Common" },
  { key: "uncommon", label: "Uncommon" },
  { key: "rare", label: "Rare" },
  { key: "mythic", label: "Mythic" },
  { key: "other", label: "Other (tokens, lands, specials)" },
];

export const CARD_TYPES: { key: CardTypeKey; label: string }[] = [
  { key: "any", label: "Any type" },
  { key: "non_basic_land", label: "Non-basic lands" },
  { key: "creature", label: "Creatures" },
  { key: "instant_sorcery", label: "Instants & sorceries" },
  { key: "artifact", label: "Artifacts" },
  { key: "enchantment", label: "Enchantments" },
  { key: "planeswalker", label: "Planeswalkers" },
  { key: "non_land", label: "Non-land cards" },
  { key: "token", label: "Tokens" },
];

export const FOILS: { key: FoilKey; label: string }[] = [
  { key: "non_foil", label: "Non-foil" },
  { key: "foil_only", label: "Foil" },
  { key: "any", label: "Both" },
];

export const ORDERS: { key: OrderKey; label: string }[] = [
  { key: "nearby", label: "Closest together" },
  { key: "oldest_first", label: "Oldest first" },
  { key: "cheapest_first", label: "Cheapest first" },
  { key: "random", label: "Random" },
];

export const STATUS_LABELS: Record<LotStatus, string> = {
  awaiting_import: "Awaiting import",
  overdue: "Awaiting import for over 7 days",
  done: "Done",
};

/** The limits of the number fields, as the server checks them (`SpecView::to_spec`). */
export const LIMITS = {
  size: { min: 1, max: 1000, integer: true },
  unlisted: { min: 1, max: 1000, integer: true },
  price: { min: 0, max: 10_000 },
  marketPrice: { min: 0, max: 10_000 },
  hits: { min: 0, max: 1000, integer: true },
  hitPrice: { min: 0, max: 100_000 },
  hitMaxPrice: { min: 0, max: 100_000, optional: true },
  age: { min: 0, max: 3650, integer: true },
  copiesPerName: { min: 1, max: 1000, integer: true },
} satisfies Record<string, NumberRules>;

/** The amount (euros) the check of the Cardmarket price starts with. */
export const DEFAULT_MARKET_LIMIT = 1;

/** How the lot filter names stock that belongs to no purchase lot. */
export const NO_PURCHASE_LOT = "L0";

/** The label of a purchase lot in the filter. */
export function lotFilterLabel(lot: string): string {
  return lot === NO_PURCHASE_LOT ? `No purchase lot (${lot})` : lot;
}

/**
 * Whether cards that may go in as ordinary ones count as hits, because hits do
 * not start above the maximum price per card.
 */
export function ordinaryCardsAreHits(spec: SpecView): boolean {
  return spec.hits > 0 && spec.hit_min_price <= spec.max_price;
}

/** A price typed with comma or point; `null` when it is not one (0–100,000). */
export function parsePrice(text: string): number | null {
  const t = text.trim().replace(",", ".");
  if (!/^\d{1,6}(\.\d{1,2})?$/.test(t)) return null;
  const value = Number(t);
  return value <= 100_000 ? value : null;
}

/** Picked lines and copies of a draft. */
export function pickedTotals(lines: LotLine[]) {
  const picked = lines.filter((l) => l.picked);
  return {
    lines: picked.length,
    copies: picked.reduce((n, l) => n + l.copies, 0),
    listedValue: picked.reduce((v, l) => v + l.copies * l.price, 0),
  };
}

/** Lines whose copies another lot or a discard took meanwhile. */
export function takenLines(lines: LotLine[]): LotLine[] {
  return lines.filter((l) => l.free < l.copies);
}

/** "12 days" / "1 day" / "—". */
export function daysText(days: number | null): string {
  if (days === null) return "—";
  return `${days} ${days === 1 ? "day" : "days"}`;
}

/** Copies that were never in the inventory (invalid counts count as 0). */
export function unlistedTotal(lines: UnlistedLine[]): number {
  return lines.reduce((n, l) => n + (Number.isFinite(l.copies) && l.copies > 0 ? l.copies : 0), 0);
}

/** "L13 ×70, L9 ×20". */
export function unlistedText(lines: UnlistedLine[]): string {
  return lines.map((l) => `${l.lot} ×${l.copies}`).join(", ");
}

/**
 * A new unlisted line: the first known purchase lot not used yet, with the
 * copies the stock would still fill (at least 1); `null` when every lot is
 * used.
 */
export function newUnlistedLine(lots: string[], lines: UnlistedLine[], size: number): UnlistedLine | null {
  const lot = lots.find((l) => !lines.some((u) => u.lot === l));
  if (lot === undefined) return null;
  const rest = (Number.isFinite(size) ? size : 0) - unlistedTotal(lines);
  return { lot, copies: Math.max(1, rest) };
}
