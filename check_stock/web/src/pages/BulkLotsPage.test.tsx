import { act, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type {
  BulkLotView,
  BulkOptions,
  BulkPreview,
  DraftView,
  LotLine,
  MarketStatusView,
  MeResponse,
  SpecView,
} from "../api/types";
import { renderApp } from "../test/renderApp";
import { fakeServer, type Call, type Reply, type Route } from "../test/server";
import {
  daysText,
  newUnlistedLine,
  parsePrice,
  pickedTotals,
  takenLines,
  unlistedText,
  unlistedTotal,
} from "./bulkLots";

const seller: MeResponse = {
  username: "seller",
  display_name: "Seller",
  permissions: ["bulk_lot.build", "bulk_lot.finish", "bulk_lot.manage"],
};
const builder: MeResponse = { username: "builder", display_name: "Builder", permissions: ["bulk_lot.build"] };

const spec: SpecView = {
  size: 4,
  unlisted: [],
  purchase_lots: [],
  rarities: ["common"],
  card_type: "any",
  exclude_basic_lands: true,
  foil: "non_foil",
  excluded_conditions: [],
  excluded_languages: [],
  max_price: 0.25,
  max_market_price: null,
  min_age_days: 90,
  max_copies_per_name: 1,
  hits: 0,
  hit_min_price: 0.5,
  hit_max_price: null,
  order: "nearby",
  seed: 1,
};

const source = { version: 3, file_name: "inventory-report-Magic.csv", imported_at: "2026-11-15T10:00:00Z" };

const options: BulkOptions = {
  source,
  default_spec: spec,
  presets: [{ label: "100 commons", spec: { ...spec, size: 100 } }],
  conditions: ["NM", "EX", "GD", "LP", "PL", "PO"],
  languages: [
    { language: "English", copies: 30 },
    { language: "German", copies: 10 },
  ],
  max_lot_price: 100000,
  max_name_chars: 120,
  purchase_lots: ["L3", "L9", "L13"],
  stock_without_lot: 0,
  max_unlisted_lines: 20,
};

function line(i: number, overrides: Partial<LotLine> = {}): LotLine {
  return {
    pile: `pile${i}`,
    copies: 1,
    hit: false,
    picked: false,
    free: 2,
    name: `Common ${i}`,
    set_code: "TST",
    collector_number: String(i),
    condition: "NM",
    language: "English",
    foil: false,
    price: 0.1,
    location: `A-0-0-${i}-L3-R`,
    purchase_lot: "L3",
    age_days: 300,
    image: `/api/bulk-lots/image/tst/${i}`,
    ...overrides,
  };
}

const summary = {
  copies: 4,
  listed_value: 0.4,
  hits: 0,
  distinct_names: 4,
  oldest_days: 300,
  newest_days: 300,
  purchase_lots: [["L3", 4]] as [string, number][],
};

function preview(overrides: Partial<BulkPreview> = {}): BulkPreview {
  return {
    source,
    size: 4,
    unlisted: 0,
    funnel: {
      steps: [
        { label: "In stock", copies: 13 },
        { label: "Rarity", copies: 12 },
      ],
      reserved: 0,
      types_unknown: 0,
      market_unknown: 0,
      hit_pool: 0,
      bottleneck: null,
    },
    lines: [1, 2, 3, 4].map((i) => line(i)),
    summary,
    default_name: "4 Commons",
    market: "off",
    market_unknown: 0,
    types_needed: 0,
    types: { state: "idle" },
    ...overrides,
  };
}

function draft(overrides: Partial<DraftView> = {}): DraftView {
  return {
    spec,
    cards_label: "Commons",
    lines: [1, 2, 3, 4].map((i) => line(i)),
    gone: 0,
    summary,
    updated_at: "2026-11-16T10:00:00Z",
    ...overrides,
  };
}

const lot: BulkLotView = {
  id: 7,
  name: "4 Commons",
  created_at: "2026-11-16",
  copies: 4,
  unlisted_copies: 0,
  pending_copies: 4,
  status: "awaiting_import",
  price: 2,
  listed_value: 0.4,
  csv_available: true,
};

function server(user: MeResponse, routes: Record<string, Route> = {}) {
  return fakeServer({
    "GET /api/auth/me": { body: user },
    "GET /api/bulk-lots/options": { body: options },
    "POST /api/bulk-lots/preview": { body: preview() },
    "GET /api/bulk-lots/types/status": { body: { state: "idle" } },
    "GET /api/bulk-lots/draft": { body: null },
    "POST /api/bulk-lots/draft": { body: draft() },
    "GET /api/bulk-lots": { body: [lot] },
    ...routes,
  });
}

const posts = (calls: Call[], path: string) => calls.filter((c) => c.method === "POST" && c.url === path);

afterEach(() => vi.unstubAllGlobals());

describe("bulk lots", () => {
  it("previews the rules and starts picking", async () => {
    const { calls } = server(seller);
    const { user } = renderApp("/bulk-lots");
    const stats = await screen.findByRole("group", { name: "The lot" });
    await waitFor(() => expect(stats).toHaveTextContent("Cards4 / 44 different names"));
    expect(stats).toHaveTextContent("Single value0.40 €listed price of these cards");
    expect(stats).toHaveTextContent("In stock for300 daysall the same age");
    expect(within(stats).queryByText("Hits")).not.toBeInTheDocument();
    expect(screen.getByRole("table", { name: "Cards of the lot" })).toHaveTextContent("A-0-0-1-L3-R");
    expect(screen.getByText("From purchase lots L3 ×4")).toBeInTheDocument();
    const funnel = screen.getByRole("region", { name: "How the cards were chosen" });
    expect(
      within(funnel)
        .getAllByRole("listitem")
        .map((li) => li.textContent),
    ).toEqual(["In stock13", "Rarity12"]);
    expect(within(funnel).queryByText("tightest rule")).not.toBeInTheDocument();

    // Chips: pressed = may go into the lot.
    const german = screen.getByRole("button", { name: /^German 10/ });
    expect(german).toHaveAttribute("aria-pressed", "true");
    await user.click(german);
    expect(german).toHaveAttribute("aria-pressed", "false");
    await user.click(screen.getByRole("button", { name: "PO" }));
    await user.click(screen.getByRole("button", { name: "Uncommon" }));
    await user.click(screen.getByRole("button", { name: "Both" }));
    await waitFor(() =>
      expect(posts(calls, "/api/bulk-lots/preview").at(-1)?.body).toMatchObject({
        spec: {
          excluded_languages: ["German"],
          excluded_conditions: ["PO"],
          rarities: ["common", "uncommon"],
          foil: "any",
        },
      }),
    );
    expect(screen.getByRole("button", { name: "Both" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: "Non-foil" })).toHaveAttribute("aria-pressed", "false");

    await user.click(screen.getByRole("button", { name: "Start picking" }));
    expect(await screen.findByText("Picked 0 of 4")).toBeInTheDocument();
    expect(posts(calls, "/api/bulk-lots/draft")[0]?.body).toMatchObject({ spec: { excluded_languages: ["German"] } });
  });

  it("a preset keeps the condition, language, finish and age choices", async () => {
    const { calls } = server(seller);
    const { user } = renderApp("/bulk-lots");
    await user.click(await screen.findByRole("button", { name: /^German 10/ }));
    await user.clear(screen.getByLabelText("In stock at least"));
    await user.type(screen.getByLabelText("In stock at least"), "30");
    await user.click(screen.getByRole("button", { name: "100 commons" }));
    expect(screen.getByLabelText("Cards in the lot")).toHaveValue("100");
    await waitFor(() =>
      expect(posts(calls, "/api/bulk-lots/preview").at(-1)?.body).toMatchObject({
        spec: { size: 100, excluded_languages: ["German"], min_age_days: 30 },
      }),
    );
  });

  it("builds a lot of only tokens, by preset or card type", async () => {
    const { calls } = server(seller, {
      "GET /api/bulk-lots/options": {
        body: {
          ...options,
          presets: [...options.presets, { label: "100 tokens", spec: { ...spec, size: 100, card_type: "token" } }],
        },
      },
    });
    const { user } = renderApp("/bulk-lots");
    const type = await screen.findByLabelText("Card type");
    await user.click(screen.getByRole("button", { name: "Uncommon" }));
    await user.selectOptions(type, "Tokens");
    // Tokens have no card rarity and are no basic lands: nothing to choose.
    expect(screen.queryByRole("button", { name: "Uncommon" })).not.toBeInTheDocument();
    expect(screen.queryByLabelText("Leave out basic lands")).not.toBeInTheDocument();
    expect(screen.getByText(/Only real tokens, no emblems or helper cards/)).toBeInTheDocument();
    await waitFor(() =>
      expect(posts(calls, "/api/bulk-lots/preview").at(-1)?.body).toMatchObject({ spec: { card_type: "token" } }),
    );

    // Another card type brings the choices back as they were.
    await user.selectOptions(type, "Any type");
    expect(screen.getByRole("button", { name: "Uncommon" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByLabelText("Leave out basic lands")).toBeChecked();

    await user.click(screen.getByRole("button", { name: "100 tokens" }));
    expect(type).toHaveValue("token");
    expect(screen.getByLabelText("Cards in the lot")).toHaveValue("100");
    await user.click(screen.getByRole("button", { name: "Add unlisted cards" }));
    await waitFor(() =>
      expect(posts(calls, "/api/bulk-lots/preview").at(-1)?.body).toMatchObject({
        spec: { size: 100, card_type: "token", unlisted: [{ lot: "L3", copies: 100 }] },
      }),
    );
  });

  it("shows hits and a short lot with its tightest rule", async () => {
    server(seller, {
      "POST /api/bulk-lots/preview": {
        body: preview({
          summary: { ...summary, copies: 3, hits: 1 },
          funnel: { ...preview().funnel, bottleneck: "Rarity" },
        }),
      },
    });
    const { user } = renderApp("/bulk-lots");
    await user.clear(await screen.findByLabelText("Guaranteed hits"));
    await user.type(screen.getByLabelText("Guaranteed hits"), "2");
    const stats = screen.getByRole("group", { name: "The lot" });
    await waitFor(() => expect(stats).toHaveTextContent("Hits1worth ≥ 0.50 €"));
    expect(stats).toHaveTextContent("Cards3 / 4");
    expect(screen.getByText(/The tightest rule is “Rarity”/)).toBeInTheDocument();
    expect(screen.getByText("Only 3 of 4 match.")).toBeInTheDocument();
    const funnel = screen.getByRole("region", { name: "How the cards were chosen" });
    const tight = within(funnel).getByText("tightest rule").closest("li");
    expect(tight).toHaveTextContent("Rarity");
    expect(tight).toHaveClass("funnel__step--tight");
  });

  it("asks for card types and shows the limiting rule", async () => {
    const { calls } = server(seller, {
      "POST /api/bulk-lots/preview": {
        body: preview({
          types_needed: 6,
          summary: { ...summary, copies: 0 },
          lines: [],
          funnel: { ...preview().funnel, bottleneck: "Card type" },
        }),
      },
      "POST /api/bulk-lots/types/load": {
        status: 202,
        body: { state: "running", started_at: "x", stage: "Card types", done: 1, total: 2 },
      },
    });
    const { user } = renderApp("/bulk-lots");
    expect(await screen.findByText(/6 cards need their card type from Scryfall/)).toBeInTheDocument();
    expect(screen.getByText(/The tightest rule is “Card type”/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Start picking" })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Look up card types" }));
    await waitFor(() => expect(posts(calls, "/api/bulk-lots/types/load")).toHaveLength(1));
  });

  it("a type lookup that stops halfway still shows the cards it found", async () => {
    // Regression: only a finished lookup refreshed the preview, though a
    // failed one keeps the types it got.
    let asked = 0;
    const { calls } = server(seller, {
      "POST /api/bulk-lots/preview": { body: preview({ types_needed: 6 }) },
      "GET /api/bulk-lots/types/status": () => {
        asked += 1;
        return {
          body:
            asked === 1
              ? { state: "running", started_at: "x", stage: "Card types", done: 1, total: 2 }
              : { state: "failed", error: "Scryfall did not answer", at: "x" },
        };
      },
    });
    renderApp("/bulk-lots");
    expect(await screen.findByText("Scryfall did not answer")).toBeInTheDocument();
    await waitFor(() => expect(posts(calls, "/api/bulk-lots/preview")).toHaveLength(2));
  });

  it("picks, replaces and finishes with the CSV", async () => {
    const lines = [1, 2, 3, 4].map((i) => line(i, { picked: i !== 2 }));
    const { calls } = server(seller, {
      "GET /api/bulk-lots/draft": { body: draft({ lines }) },
      "POST /api/bulk-lots/draft/replace": { body: { draft: draft({ lines }), added: 1 } },
      "POST /api/bulk-lots/finish": {
        body: {
          id: 7,
          name: "4 Commons",
          copies: 3,
          unlisted_copies: 0,
          price: 2,
          csv_available: true,
          data_version: 12,
        },
      },
      "GET /api/bulk-lots/7/csv": { body: "csv" },
    });
    vi.spyOn(URL, "createObjectURL").mockImplementation(vi.fn(() => "blob:local/1"));
    vi.spyOn(URL, "revokeObjectURL").mockImplementation(vi.fn());
    const names: string[] = [];
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (this: HTMLAnchorElement) {
      names.push(this.download);
    });
    const { user } = renderApp("/bulk-lots");
    await user.click(await screen.findByRole("tab", { name: "2. Pick (4)" }));
    expect(screen.getByText("Picked 3 of 4")).toBeInTheDocument();
    const second = screen.getByRole("article", { name: "Common 2" });
    await user.click(within(second).getByRole("button", { name: "Replace" }));
    await waitFor(() => expect(posts(calls, "/api/bulk-lots/draft/replace")[0]?.body).toEqual({ pile: "pile2" }));

    await user.click(screen.getByRole("button", { name: "Finish the lot…" }));
    const dialog = screen.getByRole("dialog", { name: "Finish the lot" });
    // Three of the four are picked.
    expect(within(dialog).getByLabelText("Name")).toHaveValue("3 Commons");
    const record = within(dialog).getByRole("button", { name: "Record the lot and download the CSV" });
    expect(record).toBeDisabled();
    await user.type(within(dialog).getByLabelText("Price the lot sells for (€)"), "1,50");
    expect(dialog).toHaveTextContent("3 picked copies in 3 lines, listed at 0.30 € · 0.50 € per card.");
    await user.click(record);
    await waitFor(() => expect(names).toEqual(["bulk_lot_7.csv"]));
    expect(posts(calls, "/api/bulk-lots/finish")[0]?.body).toEqual({ name: "3 Commons", price: 1.5 });
  });

  it("a refresh that started before a replacement does not bring the old card back", async () => {
    // Regression: the late answer put the replaced card back on the page,
    // where every click on it said "That card is not in your lot".
    const before = draft();
    const after = draft({ lines: [1, 3, 4, 5].map((i) => line(i, { picked: i === 1 })) });
    let answerRefresh: (reply: Reply) => void = () => undefined;
    let loads = 0;
    server(seller, {
      "GET /api/bulk-lots/draft": () => {
        loads += 1;
        return loads === 1 ? { body: before } : new Promise<Reply>((resolve) => (answerRefresh = resolve));
      },
      "PUT /api/bulk-lots/draft/picked": { body: { picked: 1 } },
      "POST /api/bulk-lots/draft/replace": { body: { draft: after, added: 1 } },
    });
    const { user } = renderApp("/bulk-lots");
    await user.click(await screen.findByRole("tab", { name: "2. Pick (4)" }));
    const button = (card: string, name: string) =>
      within(screen.getByRole("article", { name: card })).getByRole("button", { name });
    await user.click(button("Common 1", "Pick"));
    await waitFor(() => expect(loads).toBe(2));
    await user.click(button("Common 2", "Replace"));
    expect(await screen.findByRole("article", { name: "Common 5" })).toBeInTheDocument();
    await act(async () => {
      answerRefresh({ body: before });
      await new Promise((resolve) => setTimeout(resolve, 50));
    });
    expect(screen.getByRole("article", { name: "Common 5" })).toBeInTheDocument();
    expect(screen.queryByRole("article", { name: "Common 2" })).not.toBeInTheDocument();
  });

  it("sends changes one after the other, and a refused tick undoes only itself", async () => {
    const after = draft({ lines: [1, 3, 4, 5].map((i) => line(i)) });
    let answerTick: (reply: Reply) => void = () => undefined;
    let current = draft();
    const { calls } = server(seller, {
      "GET /api/bulk-lots/draft": () => ({ body: current }),
      "PUT /api/bulk-lots/draft/picked": () => new Promise<Reply>((resolve) => (answerTick = resolve)),
      "POST /api/bulk-lots/draft/replace": () => {
        current = after;
        return { body: { draft: after, added: 1 } };
      },
    });
    const { user } = renderApp("/bulk-lots");
    await user.click(await screen.findByRole("tab", { name: "2. Pick (4)" }));
    const button = (card: string, name: string) =>
      within(screen.getByRole("article", { name: card })).getByRole("button", { name });
    await user.click(button("Common 1", "Pick"));
    await waitFor(() => expect(button("Common 1", "Picked ✓")).toBeInTheDocument());
    await user.click(button("Common 2", "Replace"));
    expect(posts(calls, "/api/bulk-lots/draft/replace")).toHaveLength(0);
    answerTick({ status: 500, body: { error: { code: "internal", message: "Something went wrong" } } });
    expect(await screen.findByRole("article", { name: "Common 5" })).toBeInTheDocument();
    expect(screen.queryByRole("article", { name: "Common 2" })).not.toBeInTheDocument();
    expect(button("Common 1", "Pick")).toBeInTheDocument();
    expect(screen.getByText("Something went wrong")).toBeInTheDocument();
  });

  it("warns about cards another lot took meanwhile", async () => {
    server(seller, {
      "GET /api/bulk-lots/draft": { body: draft({ lines: [line(1, { free: 0 }), line(2)], gone: 1 }) },
    });
    const { user } = renderApp("/bulk-lots");
    await user.click(await screen.findByRole("tab", { name: "2. Pick (2)" }));
    expect(screen.getByRole("alert")).toHaveTextContent("1 card was taken by another lot or a discard meanwhile");
    expect(screen.getByText(/1 card is no longer in the stock/)).toBeInTheDocument();
    expect(
      within(screen.getByRole("article", { name: "Common 1" })).getByText("Taken meanwhile (0 free)"),
    ).toBeInTheDocument();
  });

  it("builders choose and pick but neither finish nor see prices", async () => {
    server(builder, {
      "GET /api/bulk-lots/draft": { body: draft() },
      "GET /api/bulk-lots": { body: [{ ...lot, price: null, listed_value: null }] },
    });
    const { user } = renderApp("/bulk-lots");
    await user.click(await screen.findByRole("tab", { name: "2. Pick (4)" }));
    expect(screen.queryByRole("button", { name: "Finish the lot…" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("tab", { name: "History" }));
    const table = await screen.findByRole("table", { name: "Bulk lots" });
    expect(within(table).queryByRole("columnheader", { name: "Price" })).not.toBeInTheDocument();
    expect(within(table).queryByRole("button", { name: "Undo…" })).not.toBeInTheDocument();
    expect(within(table).queryByRole("button", { name: "CSV" })).not.toBeInTheDocument();
  });

  it("undoing a lot an import already took copies of needs their number", async () => {
    const { calls } = server(seller, {
      "GET /api/bulk-lots": { body: [{ ...lot, pending_copies: 1, status: "overdue" }] },
      "POST /api/bulk-lots/7/undo": { body: { data_version: 20 } },
    });
    const { user } = renderApp("/bulk-lots");
    await user.click(await screen.findByRole("tab", { name: "History" }));
    expect(await screen.findByText("Awaiting import for over 7 days")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Undo…" }));
    const dialog = screen.getByRole("dialog");
    expect(dialog).toHaveTextContent("An import already took 3 copies of this lot out.");
    const undo = within(dialog).getByRole("button", { name: "Undo the lot" });
    expect(undo).toBeDisabled();
    await user.type(within(dialog).getByLabelText("Copies already taken out"), "3");
    await user.click(undo);
    await waitFor(() => expect(posts(calls, "/api/bulk-lots/7/undo")[0]?.body).toEqual({ confirm_removed: "3" }));
  });

  it("corrects a price with the one it showed", async () => {
    const { calls } = server(seller, { "PUT /api/bulk-lots/7/price": { body: { data_version: 21 } } });
    const { user } = renderApp("/bulk-lots");
    await user.click(await screen.findByRole("tab", { name: "History" }));
    await user.click(await screen.findByRole("button", { name: "Price…" }));
    const input = screen.getByLabelText("Price it sold for (€)");
    await user.clear(input);
    await user.type(input, "3");
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(calls.find((c) => c.method === "PUT")?.body).toEqual({ price: 3, expected: 2 }));
  });

  it("adds unlisted cards and a lot filter to the rules", async () => {
    const { calls } = server(seller, {
      "POST /api/bulk-lots/preview": {
        body: preview({ size: 1, unlisted: 3, summary: { ...summary, copies: 1 }, lines: [line(1)] }),
      },
    });
    const { user } = renderApp("/bulk-lots");
    await user.click(await screen.findByRole("button", { name: "Add unlisted cards" }));
    expect(screen.getByLabelText("Purchase lot 1")).toHaveValue("L3");
    await user.selectOptions(screen.getByLabelText("Purchase lot 1"), "L13");
    const copies = screen.getByLabelText("Purchase lot 1").parentElement?.querySelector("input");
    expect(copies).toHaveValue("4");
    await user.clear(copies!);
    await user.type(copies!, "3");
    await user.click(screen.getByRole("button", { name: "L9" }));
    await waitFor(() =>
      expect(posts(calls, "/api/bulk-lots/preview").at(-1)?.body).toMatchObject({
        spec: { size: 4, unlisted: [{ lot: "L13", copies: 3 }], purchase_lots: ["L9"] },
      }),
    );
    const stats = screen.getByRole("group", { name: "The lot" });
    await waitFor(() => expect(stats).toHaveTextContent("From stock1 / 1"));
    expect(stats).toHaveTextContent("Unlisted3L13 ×3");

    // A second line offers only the lots not used yet; removing drops it.
    await user.click(screen.getByRole("button", { name: "Add unlisted cards" }));
    const second = screen.getByLabelText("Purchase lot 2");
    expect(within(second).queryByRole("option", { name: "L13" })).not.toBeInTheDocument();
    expect(second).toHaveValue("L3");
    await user.click(screen.getByRole("button", { name: "Remove L3" }));
    expect(screen.queryByLabelText("Purchase lot 2")).not.toBeInTheDocument();
  });

  it("a lot of unlisted cards alone is recorded without picking or CSV", async () => {
    const unlistedOnly = { ...spec, size: 100, unlisted: [{ lot: "L13", copies: 100 }] };
    const { calls } = server(seller, {
      "GET /api/bulk-lots/draft": { body: draft({ spec: unlistedOnly, lines: [], cards_label: "Cards" }) },
      "POST /api/bulk-lots/finish": {
        body: {
          id: 8,
          name: "100 Tokens",
          copies: 0,
          unlisted_copies: 100,
          price: 5,
          csv_available: false,
          data_version: 13,
        },
      },
      "GET /api/bulk-lots": { body: [{ ...lot, copies: 0, unlisted_copies: 100, pending_copies: 0, status: "done" }] },
      "GET /api/bulk-lots/7/cards": { body: { cards: [], unlisted: [{ lot: "L13", copies: 100 }] } },
    });
    const { user } = renderApp("/bulk-lots");
    await user.click(await screen.findByRole("tab", { name: "2. Pick (0)" }));
    expect(screen.getByText(/Plus 100 unlisted cards \(L13 ×100\)/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Finish the lot…" }));
    const dialog = screen.getByRole("dialog", { name: "Finish the lot" });
    expect(within(dialog).getByLabelText("Name")).toHaveValue("100 Cards");
    await user.clear(within(dialog).getByLabelText("Name"));
    await user.type(within(dialog).getByLabelText("Name"), "100 Tokens");
    await user.type(within(dialog).getByLabelText("Price the lot sells for (€)"), "5");
    expect(dialog).toHaveTextContent("100 unlisted (L13 ×100) · 0.05 € per card.");
    expect(dialog).toHaveTextContent("there is no CSV");
    await user.click(within(dialog).getByRole("button", { name: "Record the lot" }));
    await waitFor(() => expect(posts(calls, "/api/bulk-lots/finish")).toHaveLength(1));
    expect(calls.some((c) => c.url.endsWith("/csv"))).toBe(false);

    const table = await screen.findByRole("table", { name: "Bulk lots" });
    expect(table).toHaveTextContent("×100 (100 unlisted)");
    await user.click(within(table).getByRole("button", { name: "Cards" }));
    expect(await screen.findByText("×100 unlisted cards from L13")).toBeInTheDocument();
  });

  it("suggests a name with the cards really in the lot and keeps a typed one", async () => {
    // Regression: the name said how many cards were asked for.
    let current = draft({
      spec: { ...spec, size: 1000, unlisted: [{ lot: "L13", copies: 20 }] },
      cards_label: "Uncommons",
      lines: [1, 2, 3].map((i) => line(i, { picked: i === 1, copies: 2 })),
    });
    server(seller, {
      "GET /api/bulk-lots/draft": () => ({ body: current }),
      "PUT /api/bulk-lots/draft/picked": (call) => {
        const { piles, picked } = call.body as { piles: string[]; picked: boolean };
        current = { ...current, lines: current.lines.map((l) => (piles.includes(l.pile) ? { ...l, picked } : l)) };
        return { body: { picked: 1 } };
      },
    });
    const { user } = renderApp("/bulk-lots");
    await user.click(await screen.findByRole("tab", { name: "2. Pick (3)" }));
    const name = () => within(screen.getByRole("dialog", { name: "Finish the lot" })).getByLabelText("Name");
    const pick = (card: string) =>
      user.click(within(screen.getByRole("article", { name: card })).getByRole("button", { name: "Pick" }));

    await user.click(screen.getByRole("button", { name: "Finish the lot…" }));
    expect(name()).toHaveValue("22 Uncommons");
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    await pick("Common 2");
    await user.click(screen.getByRole("button", { name: "Finish the lot…" }));
    expect(name()).toHaveValue("24 Uncommons");

    await user.clear(name());
    await user.type(name(), "Mixed box");
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    await pick("Common 3");
    await user.click(screen.getByRole("tab", { name: "History" }));
    await user.click(screen.getByRole("tab", { name: "2. Pick (3)" }));
    await user.click(screen.getByRole("button", { name: "Finish the lot…" }));
    expect(name()).toHaveValue("Mixed box");
  });

  it("offers stock without a purchase lot in the filter, but not for unlisted cards", async () => {
    const { calls } = server(seller, {
      "GET /api/bulk-lots/options": { body: { ...options, stock_without_lot: 64 } },
    });
    const { user } = renderApp("/bulk-lots");
    await user.click(await screen.findByRole("button", { name: "No purchase lot (L0)" }));
    await waitFor(() =>
      expect(posts(calls, "/api/bulk-lots/preview").at(-1)?.body).toMatchObject({ spec: { purchase_lots: ["L0"] } }),
    );
    await user.click(screen.getByRole("button", { name: "Add unlisted cards" }));
    const choices = within(screen.getByLabelText("Purchase lot 1")).getAllByRole("option");
    expect(choices.map((o) => o.textContent)).toEqual(["L3", "L9", "L13"]);
  });

  it("does not offer L0 when all stock has a purchase lot", async () => {
    server(seller);
    renderApp("/bulk-lots");
    expect(await screen.findByRole("button", { name: "L13" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /L0/ })).not.toBeInTheDocument();
  });

  it("highlights “Any” while no purchase lot is chosen, and strikes nothing through", async () => {
    // Regression: every lot looked excluded although all were used.
    const { calls } = server(seller);
    const { user } = renderApp("/bulk-lots");
    const any = await screen.findByRole("button", { name: "Any" });
    const chip = (lot: string) => screen.getByRole("button", { name: lot });
    expect(any).toHaveAttribute("aria-pressed", "true");
    for (const lot of ["L3", "L9", "L13"]) expect(chip(lot)).toHaveClass("chip--neutral");

    await user.click(chip("L9"));
    expect(any).toHaveAttribute("aria-pressed", "false");
    expect(chip("L9")).toHaveAttribute("aria-pressed", "true");
    expect(chip("L3")).not.toHaveClass("chip--neutral");
    await waitFor(() =>
      expect(posts(calls, "/api/bulk-lots/preview").at(-1)?.body).toMatchObject({ spec: { purchase_lots: ["L9"] } }),
    );
    await user.click(any);
    expect(any).toHaveAttribute("aria-pressed", "true");
    expect(chip("L9")).toHaveAttribute("aria-pressed", "false");
    await waitFor(() =>
      expect(posts(calls, "/api/bulk-lots/preview").at(-1)?.body).toMatchObject({ spec: { purchase_lots: [] } }),
    );
  });

  it("keeps the rules while another tab is open", async () => {
    // Regression: coming back from the history started from the defaults.
    server(seller);
    const { user } = renderApp("/bulk-lots");
    await user.click(await screen.findByRole("button", { name: "Uncommon" }));
    await user.clear(screen.getByLabelText("Cards in the lot"));
    await user.type(screen.getByLabelText("Cards in the lot"), "77");
    await user.click(screen.getByRole("tab", { name: "History" }));
    expect(screen.queryByLabelText("Cards in the lot")).not.toBeInTheDocument();
    await user.click(screen.getByRole("tab", { name: "1. Choose cards" }));
    expect(screen.getByLabelText("Cards in the lot")).toHaveValue("77");
    expect(screen.getByRole("button", { name: "Uncommon" })).toHaveAttribute("aria-pressed", "true");
  });

  it("an empty or invalid number never reaches the rules", async () => {
    // Regression: an emptied field was sent as null and answered with "The
    // request body is not valid for this endpoint".
    const { calls } = server(seller);
    const { user } = renderApp("/bulk-lots");
    await user.click(await screen.findByRole("button", { name: "Add unlisted cards" }));
    const fields: [string, string, string][] = [
      ["Cards in the lot", "1001", "50"],
      ["Unlisted cards from L3", "0", "3"],
      ["Max per card", "10001", "0,30"],
      ["Guaranteed hits", "1,5", "2"],
      ["Hit worth at least", "-1", "0,60"],
      ["Hit worth at most", "x", "2"],
      ["In stock at least", "3651", "30"],
      ["Copies per name", "0", "2"],
    ];
    for (const [label, wrong, right] of fields) {
      const field = screen.getByLabelText(label);
      await user.clear(field);
      if (label !== "Hit worth at most") expect(field, label).toHaveAttribute("aria-invalid", "true");
      await user.type(field, wrong);
      expect(field, label).toHaveAttribute("aria-invalid", "true");
      await user.clear(field);
      await user.type(field, right);
      expect(field, label).not.toHaveAttribute("aria-invalid");
    }
    await waitFor(() =>
      expect(posts(calls, "/api/bulk-lots/preview").at(-1)?.body).toMatchObject({
        spec: {
          size: 50,
          unlisted: [{ lot: "L3", copies: 3 }],
          max_price: 0.3,
          hits: 2,
          hit_min_price: 0.6,
          hit_max_price: 2,
          min_age_days: 30,
          max_copies_per_name: 2,
        },
      }),
    );
    for (const { body } of posts(calls, "/api/bulk-lots/preview")) {
      const sent = (body as { spec: SpecView }).spec;
      for (const [key, value] of Object.entries(sent))
        if (key !== "hit_max_price" && key !== "max_market_price") expect(value, key).not.toBeNull();
      expect(sent.size).toBeGreaterThanOrEqual(1);
      expect(sent.size).toBeLessThanOrEqual(1000);
    }

    // A preset replaces invalid text, also when its value was the last valid one.
    await user.click(screen.getByRole("button", { name: "100 commons" }));
    const size = screen.getByLabelText("Cards in the lot");
    await user.clear(size);
    await user.click(screen.getByRole("button", { name: "100 commons" }));
    expect(screen.getByLabelText("Cards in the lot")).toHaveValue("100");
  });

  it("an empty maximum hit price means no limit", async () => {
    const { calls } = server(seller);
    const { user } = renderApp("/bulk-lots");
    const most = await screen.findByLabelText("Hit worth at most");
    expect(most).toHaveValue("");
    await user.type(most, "2");
    const last = () => (posts(calls, "/api/bulk-lots/preview").at(-1)?.body as { spec: SpecView }).spec.hit_max_price;
    await waitFor(() => expect(last()).toBe(2));
    await user.clear(most);
    expect(most).not.toHaveAttribute("aria-invalid");
    await waitFor(() => expect(last()).toBeNull());
  });

  it("says which cards count as hits, how many there are and when ordinary ones do", async () => {
    server(seller, {
      "POST /api/bulk-lots/preview": (call) => {
        const { hits } = (call.body as { spec: SpecView }).spec;
        return { body: preview({ funnel: { ...preview().funnel, hit_pool: hits > 0 ? 1215 : 0 } }) };
      },
    });
    const { user } = renderApp("/bulk-lots");
    const group = await screen.findByRole("group", { name: "Hits" });
    expect(group).toHaveTextContent(/the chosen rarities and all other rules apply to them too/i);
    expect(group).not.toHaveTextContent(/qualif/);
    await user.clear(screen.getByLabelText("Guaranteed hits"));
    await user.type(screen.getByLabelText("Guaranteed hits"), "2");
    await waitFor(() => expect(group).toHaveTextContent("1,215 copies in stock qualify as hits."));
    expect(within(group).queryByText(/ordinary cards/)).not.toBeInTheDocument();

    const least = screen.getByLabelText("Hit worth at least");
    await user.clear(least);
    await user.type(least, "0,25");
    expect(within(group).getByText(/ordinary cards count as hits, too/)).toHaveTextContent(
      "0.25 € is not above the maximum of 0.25 € per card",
    );
    // Tokens have no rarity to follow.
    await user.selectOptions(screen.getByLabelText("Card type"), "Tokens");
    expect(group).not.toHaveTextContent(/rarities/);
  });

  describe("the check of the Cardmarket price", () => {
    const loaded: MarketStatusView = {
      configured: true,
      job: { state: "finished", at: "2026-12-30T08:00:00Z" },
      loaded: { version: 1, loaded_at: "2026-12-30T08:00:00Z", day: "2026-12-30", cards: 7, products: 7 },
      stock_changed: false,
    };
    const running: MarketStatusView = {
      configured: true,
      job: { state: "running", started_at: "x", stage: "Fetching latest prices", done: 0, total: null },
      loaded: null,
      stock_changed: false,
    };
    const lastSpec = (calls: Call[]) =>
      (posts(calls, "/api/bulk-lots/preview").at(-1)?.body as { spec: SpecView }).spec;

    it("is off by default and asks for no prices", async () => {
      const { calls } = server(seller);
      renderApp("/bulk-lots");
      expect(await screen.findByLabelText("Check the current Cardmarket price")).not.toBeChecked();
      await screen.findByRole("group", { name: "The lot" });
      expect(lastSpec(calls).max_market_price).toBeNull();
      expect(calls.some((c) => c.url.includes("/market/"))).toBe(false);
    });

    it("loads the prices, then previews with the check and counts cards without a price", async () => {
      let status = running;
      let polls = 0;
      const { calls } = server(seller, {
        "GET /api/bulk-lots/market/status": () => {
          polls += 1;
          if (polls > 1) status = loaded;
          return { body: status };
        },
        "POST /api/bulk-lots/market/load": () => ({ status: 202, body: status }),
        "POST /api/bulk-lots/preview": (call) => {
          if ((call.body as { spec: SpecView }).spec.max_market_price === null) return { body: preview() };
          return {
            body:
              status === loaded
                ? preview({
                    market: "done",
                    market_unknown: 1,
                    funnel: { ...preview().funnel, market_unknown: 40 },
                  })
                : preview({ market: "missing" }),
          };
        },
      });
      const { user } = renderApp("/bulk-lots");
      await user.click(await screen.findByLabelText("Check the current Cardmarket price"));
      const limit = screen.getByLabelText("Max Cardmarket price");
      expect(limit).toHaveValue("1");
      expect(await screen.findByText("The Cardmarket check has not run.")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Start picking" })).toBeDisabled();

      expect(
        await screen.findByText(/40 copies have no Cardmarket price and stay in unchecked, 1 of them in this lot/),
      ).toBeInTheDocument();
      expect(screen.queryByText("The Cardmarket check has not run.")).not.toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Start picking" })).toBeEnabled();

      await user.clear(limit);
      await user.type(limit, "0,80");
      await waitFor(() => expect(lastSpec(calls).max_market_price).toBe(0.8));
      // A preset keeps the check, like the other choices about the cards.
      await user.click(screen.getByRole("button", { name: "100 commons" }));
      await waitFor(() => expect(lastSpec(calls)).toMatchObject({ size: 100, max_market_price: 0.8 }));
      await user.click(screen.getByLabelText("Check the current Cardmarket price"));
      await waitFor(() => expect(lastSpec(calls).max_market_price).toBeNull());
      expect(screen.queryByLabelText("Max Cardmarket price")).not.toBeInTheDocument();
    });

    it("says when the tracker fails and starts no lot, but the page keeps working", async () => {
      const failed: MarketStatusView = {
        ...running,
        job: { state: "failed", error: "Price fetch failed", at: "2026-12-30T08:00:00Z" },
      };
      const { calls } = server(seller, {
        "GET /api/bulk-lots/market/status": { body: failed },
        "POST /api/bulk-lots/market/load": { status: 202, body: failed },
        "POST /api/bulk-lots/preview": (call) => ({
          body: preview({
            market: (call.body as { spec: SpecView }).spec.max_market_price === null ? "off" : "missing",
          }),
        }),
      });
      const { user } = renderApp("/bulk-lots");
      await user.click(await screen.findByLabelText("Check the current Cardmarket price"));
      expect(await screen.findByText("Price fetch failed")).toBeInTheDocument();
      expect(await screen.findByText("The Cardmarket check has not run.")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Start picking" })).toBeDisabled();
      expect(screen.getByRole("table", { name: "Cards of the lot" })).toBeInTheDocument();
      await user.click(screen.getByLabelText("Check the current Cardmarket price"));
      await waitFor(() => expect(screen.getByRole("button", { name: "Start picking" })).toBeEnabled());
      expect(posts(calls, "/api/bulk-lots/draft")).toHaveLength(0);
    });

    it("loads the prices for replacements while picking, too", async () => {
      const { calls } = server(seller, {
        "GET /api/bulk-lots/draft": { body: draft({ spec: { ...spec, max_market_price: 1 } }) },
        "GET /api/bulk-lots/market/status": { body: loaded },
        "POST /api/bulk-lots/market/load": { status: 202, body: loaded },
      });
      const { user } = renderApp("/bulk-lots");
      await user.click(await screen.findByRole("tab", { name: "2. Pick (4)" }));
      expect(await screen.findByText(/Replacements cost at most 1\.00 € on Cardmarket/)).toBeInTheDocument();
      await waitFor(() => expect(posts(calls, "/api/bulk-lots/market/load")).toHaveLength(1));
    });
  });

  it("rules", () => {
    expect(
      unlistedTotal([
        { lot: "L1", copies: 3 },
        { lot: "L2", copies: Number.NaN },
      ]),
    ).toBe(3);
    expect(
      unlistedText([
        { lot: "L13", copies: 70 },
        { lot: "L9", copies: 20 },
      ]),
    ).toBe("L13 ×70, L9 ×20");
    expect(newUnlistedLine(["L3", "L13"], [], 100)).toEqual({ lot: "L3", copies: 100 });
    expect(newUnlistedLine(["L3", "L13"], [{ lot: "L3", copies: 70 }], 100)).toEqual({ lot: "L13", copies: 30 });
    expect(newUnlistedLine(["L3"], [{ lot: "L3", copies: 120 }], 100)).toBeNull();
    expect(newUnlistedLine(["L3", "L13"], [{ lot: "L3", copies: 120 }], 100)).toEqual({ lot: "L13", copies: 1 });
    expect(parsePrice("1,50")).toBe(1.5);
    expect(parsePrice("100000")).toBe(100000);
    for (const bad of ["", "-1", "100000.01", "1.234", "x"]) expect(parsePrice(bad), bad).toBeNull();
    const lines = [line(1, { picked: true, copies: 2 }), line(2), line(3, { free: 0 })];
    expect(pickedTotals(lines)).toEqual({ lines: 1, copies: 2, listedValue: 0.2 });
    expect(takenLines(lines).map((l) => l.pile)).toEqual(["pile3"]);
    expect(daysText(1)).toBe("1 day");
    expect(daysText(null)).toBe("—");
  });
});
