import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { opener } from "../test/fixtures";
import { renderApp } from "../test/renderApp";
import { BUNDLE, KIT, sealedDetail, sealedRow, sealedSettings, sealedStatus } from "../test/sealedFixtures";
import { fakeServer } from "../test/server";

function server(extra: Parameters<typeof fakeServer>[0] = {}) {
  return fakeServer({
    "GET /api/auth/me": { body: opener },
    "GET /api/sealed-ev/settings": { body: sealedSettings({ field: "avg7" }) },
    "GET /api/sealed-ev/status": { body: sealedStatus() },
    [`GET /api/sealed-ev/products/${BUNDLE}`]: { body: sealedDetail() },
    ...extra,
  });
}

describe("sealed EV product", () => {
  it("shows the figures, the spread, the cards, the packs and the rest", async () => {
    const { calls } = server();
    renderApp(`/sealed-ev/${BUNDLE}`);
    expect(await screen.findByRole("heading", { name: "Tarkir: Dragonstorm Bundle" })).toBeInTheDocument();
    expect(screen.getByText(/Bundle · Tarkir: Dragonstorm \(TDM\) · released 2025-04-11/)).toBeInTheDocument();
    expect(screen.getByText(/Card price Avg 7-day · sealed Trend · bulk cutoff 0.50 €/)).toBeInTheDocument();
    const sealed = screen.getByText("Sealed").closest(".kpi") as HTMLElement;
    expect(within(sealed).getByRole("link", { name: "150.00 €" })).toHaveAttribute("rel", "noopener noreferrer");
    expect(screen.getByText("EV (≥ 0.50 €)").closest(".kpi")).toHaveTextContent("165.00 €");
    expect(screen.getByText("EV per pack (30 packs)").closest(".kpi")).toHaveTextContent("5.50 €");

    expect(screen.getByRole("heading", { name: "What one copy opens to" })).toBeInTheDocument();
    expect(screen.getByText("Typical (median)").closest(".kpi")).toHaveTextContent("46.90 €");
    expect(screen.getByText("Chance to reach the sealed price").closest(".kpi")).toHaveTextContent("62%");
    expect(screen.getByText(/2,000 simulated openings/)).toBeInTheDocument();

    const globe = screen.getByRole("row", { name: /Dragonstorm Globe/ });
    expect(globe).toHaveTextContent("TDM #241");
    expect(globe).toHaveTextContent("0.06");
    expect(globe).toHaveTextContent("2.40 €");
    expect(globe).toHaveTextContent("12/14 d");
    expect(within(globe).getByRole("link", { name: /Dragonstorm Globe/ })).toHaveAttribute(
      "href",
      "https://www.cardmarket.com/en/Magic/Products?idProduct=812345",
    );
    const promo = screen.getAllByRole("row", { name: /Bundle Promo/ })[0];
    expect(promo).toHaveTextContent("always included");
    expect(promo).toHaveTextContent("✦");

    expect(screen.getByRole("heading", { name: "9 × Play booster (TDM): EV 5.50 € per pack" })).toBeInTheDocument();
    const rare = screen.getByRole("row", { name: /Rare mythic/ });
    expect(rare).toHaveTextContent("120");
    expect(rare).toHaveTextContent("3.25 €");
    const wildcard = screen.getByRole("row", { name: /Foil wildcard/ });
    expect(within(wildcard).getByText("90%")).toHaveClass("warning-text");

    expect(screen.getByText(/Tarkir Dragonstorm Land Pack/)).toHaveTextContent("decklist not available");
    expect(screen.getByText("Not valued: Spindown life counter")).toBeInTheDocument();
    expect(calls.find((c) => c.url.startsWith(`/api/sealed-ev/products/${BUNDLE}?`))?.url).toBe(
      `/api/sealed-ev/products/${BUNDLE}?field=avg7&sealed_field=trend&cutoff=0.5&foil_needs_sales=true`,
    );
  });

  it("explains products without an EV", async () => {
    server({
      [`GET /api/sealed-ev/products/${KIT}`]: {
        body: sealedDetail({
          row: sealedRow({
            id_product: KIT,
            name: "Prerelease Pack",
            kind: "prerelease_kit",
            state: "pack_data_missing",
            ev: null,
            ratio: null,
            note: "pack contents missing",
            note_detail: "TDM prerelease",
          }),
          packs: [],
          top: [],
          promos: [],
          land_packs: [],
          extras: [],
          spread: null,
        }),
      },
    });
    renderApp(`/sealed-ev/${KIT}`);
    expect(await screen.findByText("pack contents missing (TDM prerelease)")).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "What one copy opens to" })).not.toBeInTheDocument();
  });

  it("asks to load first when nothing is loaded", async () => {
    server({ "GET /api/sealed-ev/status": { body: sealedStatus({ loaded: null }) } });
    renderApp(`/sealed-ev/${BUNDLE}`);
    expect(await screen.findByText(/The sealed products are not loaded yet/)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Load them on the ranking page." })).toHaveAttribute("href", "/sealed-ev");
  });

  it("refuses addresses that are not product ids", async () => {
    server();
    renderApp("/sealed-ev/abc");
    expect(await screen.findByText("This is not a sealed product address.")).toBeInTheDocument();
  });
});
