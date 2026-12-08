// Server answers for the sealed EV tests.

import type {
  JobStatus,
  SealedProductDetail,
  SealedRankingRow,
  SealedRankingView,
  SealedSettings,
  SealedSettingsView,
  SealedStatusView,
} from "../api/types";

export const BOX = 900;
export const BUNDLE = 902;
export const KIT = 903;

export const sealedDefaults: SealedSettings = {
  field: "trend",
  sealed_field: "trend",
  cutoff: 0.5,
  foil_needs_sales: true,
  sort: "ratio",
  desc: true,
  kind: "all",
  hide_unvalued: false,
};

export function sealedSettings(settings: Partial<SealedSettings> = {}): SealedSettingsView {
  return { settings: { ...sealedDefaults, ...settings }, defaults: sealedDefaults };
}

export const idle: JobStatus = { state: "idle" };
export const finished: JobStatus = { state: "finished", at: "2026-12-08T08:00:00Z" };

export function sealedStatus(overrides: Partial<SealedStatusView> = {}): SealedStatusView {
  return {
    configured: true,
    load: finished,
    sales: finished,
    loaded: {
      version: 2,
      loaded_at: "2026-12-08T08:00:00Z",
      products: 3,
      valued: 2,
      since: "2023-12-08",
      catalog_version: "5.2.2+20261207",
      catalog_date: "2026-12-07",
      catalog_stale: false,
      set_files: 127,
      missing_sets: 0,
      stale_sets: 0,
      sales_loaded: true,
      sales_error: null,
    },
    ...overrides,
  };
}

export function sealedRow(overrides: Partial<SealedRankingRow> = {}): SealedRankingRow {
  return {
    id_product: BOX,
    name: "Tarkir: Dragonstorm Play Booster Box",
    kind: "booster_box",
    subtype: "play",
    set_code: "TDM",
    set_name: "Tarkir: Dragonstorm",
    release_date: "2025-04-11",
    state: "ready",
    sealed_price: 150,
    sealed_low: 145,
    stale_sealed: null,
    ev: {
      ev: 165,
      gross: 190.5,
      liquid: 120.25,
      per_pack: 5.5,
      packs: 30,
      copies: 420,
      coverage: 0.99,
      counted: 60.5,
      foil_fallback: 0,
      unvalued_decks: 0,
    },
    ratio: 1.1,
    note: "",
    note_detail: null,
    cardmarket_url: `https://www.cardmarket.com/en/Magic/Products?idProduct=${BOX}`,
    ...overrides,
  };
}

export function sealedRanking(rows?: SealedRankingRow[]): SealedRankingView {
  const all = rows ?? [
    sealedRow(),
    sealedRow({
      id_product: BUNDLE,
      name: "Tarkir: Dragonstorm Bundle",
      kind: "bundle",
      subtype: "default",
      sealed_price: 45,
      ratio: 1.0,
      ev: { ...sealedRow().ev!, ev: 45, per_pack: 4.5, packs: 9 },
      note: "land pack not valued",
    }),
    sealedRow({
      id_product: KIT,
      name: "Tarkir: Dragonstorm Prerelease Pack",
      kind: "prerelease_kit",
      subtype: "prerelease_kit",
      state: "pack_data_missing",
      ev: null,
      ratio: null,
      note: "pack contents missing",
      note_detail: "TDM prerelease",
    }),
  ];
  return { version: 2, rows: all, total: all.length, valued: all.filter((r) => r.state === "ready").length };
}

export function sealedDetail(overrides: Partial<SealedProductDetail> = {}): SealedProductDetail {
  return {
    version: 2,
    row: sealedRow({ id_product: BUNDLE, name: "Tarkir: Dragonstorm Bundle", kind: "bundle", subtype: "default" }),
    packs: [
      {
        set_code: "TDM",
        booster: "play",
        name: null,
        count: 9,
        ev: 5.5,
        gross: 6.35,
        liquid: 4.1,
        cards: 14,
        sheets: [
          { name: "rareMythic", foil: false, cards: 120, picks: 1, ev_per_pick: 3.25, ev_per_pack: 3.25, coverage: 1 },
          { name: "foilWildcard", foil: true, cards: 280, picks: 1, ev_per_pick: 1.5, ev_per_pack: 1.5, coverage: 0.9 },
        ],
      },
    ],
    top: [
      {
        rank: 1,
        name: "Dragonstorm Globe",
        set_code: "tdm",
        number: "241",
        rarity: "mythic",
        foil: false,
        fixed: false,
        expected: 0.06,
        unit: 40,
        foil_fallback: false,
        counted: true,
        value: 2.4,
        sale_days: 12,
        observed_days: 14,
        liquidity: 1,
        note: "",
        cardmarket_url: "https://www.cardmarket.com/en/Magic/Products?idProduct=812345",
      },
      {
        rank: 2,
        name: "Bundle Promo",
        set_code: "ptdm",
        number: "300",
        rarity: "rare",
        foil: true,
        fixed: true,
        expected: 1,
        unit: 2,
        foil_fallback: false,
        counted: true,
        value: 2,
        sale_days: 5,
        observed_days: 14,
        liquidity: 0.71,
        note: "",
        cardmarket_url: null,
      },
    ],
    promos: [
      {
        name: "Bundle Promo",
        set_code: "ptdm",
        number: "300",
        foil: true,
        count: 1,
        unit: 2,
        line: 2,
        counted: true,
        note: "",
        cardmarket_url: null,
      },
    ],
    land_packs: [{ name: "Tarkir Dragonstorm Land Pack", count: 1, ev: null, copies: 0 }],
    extras: [{ name: "Spindown life counter", count: 1 }],
    spread: { samples: 2000, mean: 51.5, p10: 38.2, median: 46.9, p90: 70.4, chance_at_least_sealed: 0.62 },
    ...overrides,
  };
}
