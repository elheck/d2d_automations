// Helpers of the sealed EV pages: labels and texts. The values all come from
// the server (check_stock_core::sealed_ev); nothing is computed here.

import type { SealedKindFilter, SealedKindKey, SealedRankingSort } from "../api/types";

export const KIND_LABELS: Record<SealedKindKey, string> = {
  booster_box: "Booster box",
  booster_pack: "Booster pack",
  bundle: "Bundle",
  prerelease_kit: "Prerelease kit",
};

export const KIND_FILTERS: { value: SealedKindFilter; label: string }[] = [
  { value: "all", label: "All kinds" },
  { value: "booster_box", label: "Booster boxes" },
  { value: "booster_pack", label: "Booster packs" },
  { value: "bundle", label: "Bundles" },
  { value: "prerelease_kit", label: "Prerelease kits" },
];

/** `booster_box` + `collector` → `Booster box · collector`. */
export function kindText(kind: SealedKindKey, subtype: string | null): string {
  const label = KIND_LABELS[kind];
  if (!subtype || subtype === "default") return label;
  return `${label} · ${subtype.replaceAll("_", " ")}`;
}

/** Ranking columns; `sort` = the key to sort by (none: not sortable). */
export const SEALED_RANKING_COLUMNS: { label: string; sort?: SealedRankingSort; numeric?: boolean }[] = [
  { label: "Product", sort: "name" },
  { label: "Kind" },
  { label: "Set" },
  { label: "Released", sort: "release" },
  { label: "Sealed", sort: "sealed", numeric: true },
  { label: "EV", sort: "ev", numeric: true },
  { label: "EV/Sealed", sort: "ratio", numeric: true },
  { label: "Liquid EV", sort: "liquid", numeric: true },
  { label: "EV/pack", sort: "per_pack", numeric: true },
  { label: "Priced", sort: "coverage", numeric: true },
  { label: "Notes" },
];

/** MTGJSON's sheet names in words: `rareMythic` → `Rare mythic`, `foilCommon` → `Foil common`. */
export function sheetLabel(name: string): string {
  const words = name
    .replace(/([a-z])([A-Z0-9])/g, "$1 $2")
    .replace(/([0-9])([A-Za-z])/g, "$1 $2")
    .replaceAll("_", " ")
    .toLowerCase()
    .trim();
  return words ? words.charAt(0).toUpperCase() + words.slice(1) : name;
}

/** A pack type's name: MTGJSON's own, else `play` → `Play booster`. */
export function boosterLabel(code: string, name: string | null): string {
  if (name) return name;
  const words = sheetLabel(code);
  return words.toLowerCase().endsWith("booster") ? words : `${words} booster`;
}

/** Expected copies or picks: `0.75`, `2.25`, `9`. */
export function formatExpected(value: number): string {
  if (Number.isInteger(value)) return String(value);
  return value >= 0.01 ? value.toFixed(2) : value.toPrecision(2);
}

/** A share as a whole percentage: `0.853` → `85%`. */
export function formatShare(value: number | null): string {
  return value === null ? "—" : `${Math.round(value * 100)}%`;
}
