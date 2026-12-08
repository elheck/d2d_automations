import { screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { SealedStatusView } from "../api/types";
import { admin, analyst, opener } from "../test/fixtures";
import { renderApp } from "../test/renderApp";
import { BOX, BUNDLE, idle, sealedRanking, sealedRow, sealedSettings, sealedStatus } from "../test/sealedFixtures";
import { fakeServer, type Call } from "../test/server";

const rankingCalls = (calls: Call[]) => calls.filter((c) => c.url.startsWith("/api/sealed-ev/ranking"));

function server(extra: Parameters<typeof fakeServer>[0] = {}) {
  return fakeServer({
    "GET /api/auth/me": { body: opener },
    "GET /api/sealed-ev/settings": { body: sealedSettings() },
    "GET /api/sealed-ev/status": { body: sealedStatus() },
    "GET /api/sealed-ev/ranking": { body: sealedRanking() },
    "PUT /api/sealed-ev/settings": (call) => ({ body: { settings: call.body, defaults: sealedSettings().defaults } }),
    ...extra,
  });
}

describe("sealed EV ranking", () => {
  it("shows boxes, bundles and kits with their figures", async () => {
    const { calls } = server();
    renderApp("/sealed-ev");
    const box = await screen.findByRole("row", { name: /Play Booster Box/ });
    expect(box).toHaveTextContent("Booster box · play");
    expect(box).toHaveTextContent("Tarkir: Dragonstorm");
    expect(box).toHaveTextContent("150.00 €");
    expect(box).toHaveTextContent("165.00 €");
    expect(box).toHaveTextContent("1.10×");
    expect(box).toHaveTextContent("120.25 €");
    expect(box).toHaveTextContent("5.50 €");
    expect(box).toHaveTextContent("99%");
    expect(within(box).getByRole("link", { name: /Play Booster Box/ })).toHaveAttribute("href", `/sealed-ev/${BOX}`);
    const bundle = screen.getByRole("row", { name: /Bundle/ });
    expect(bundle).toHaveTextContent("land pack not valued");
    expect(within(bundle).getByText("Bundle", { exact: true })).toBeInTheDocument();
    const kit = screen.getByRole("row", { name: /Prerelease Pack/ });
    expect(kit).toHaveClass("row--muted");
    expect(kit).toHaveTextContent("Prerelease kit · prerelease kit");
    expect(within(kit).getByText("pack contents missing")).toHaveAttribute("title", "TDM prerelease");
    expect(
      screen.getByText(/3 products released since 2023-12-08 · 2 with an EV · 127 MTGJSON set files/),
    ).toBeInTheDocument();
    expect(screen.getByText("3 products · 2 with an EV")).toBeInTheDocument();
    expect(rankingCalls(calls)[0]?.url).toBe(
      "/api/sealed-ev/ranking?field=trend&sealed_field=trend&cutoff=0.5&foil_needs_sales=true&sort=ratio&desc=true&filter=&kind=all&hide_unvalued=false",
    );
  });

  it("marks a stale sealed price", async () => {
    server({ "GET /api/sealed-ev/ranking": { body: sealedRanking([sealedRow({ stale_sealed: 190 })]) } });
    renderApp("/sealed-ev");
    const box = await screen.findByRole("row", { name: /Play Booster Box/ });
    const ratio = within(box).getByText(/1.10×/);
    expect(ratio).toHaveTextContent("⚠");
    expect(ratio).toHaveAttribute("title", expect.stringContaining("190.00 €"));
  });

  it("loads for everyone and follows the progress", async () => {
    let state: SealedStatusView = sealedStatus({ load: idle, sales: idle, loaded: null });
    let polls = 0;
    const { calls } = server({
      "GET /api/sealed-ev/status": () => {
        polls += 1;
        if (state.load.state === "running" && polls > 3) state = sealedStatus();
        return { body: state };
      },
      "POST /api/sealed-ev/load": () => {
        state = sealedStatus({
          load: { state: "running", started_at: "x", stage: "Downloading MTGJSON set files…", done: 40, total: 127 },
          loaded: null,
        });
        return { status: 202, body: state };
      },
    });
    const { user } = renderApp("/sealed-ev");
    expect(await screen.findByText(/Nothing loaded yet. The first load downloads about 170 MB/)).toBeInTheDocument();
    expect(rankingCalls(calls)).toHaveLength(0);
    await user.click(screen.getByRole("button", { name: "Load sealed products" }));
    expect(calls.find((c) => c.method === "POST")?.body).toEqual({ refresh_mtgjson: false });
    expect(await screen.findByText("Downloading MTGJSON set files… 40/127")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Load sealed products" })).toBeDisabled();
    expect(await screen.findByRole("row", { name: /Play Booster Box/ }, { timeout: 5000 })).toBeInTheDocument();
  });

  it("asks MTGJSON again only on request", async () => {
    const { calls } = server({ "POST /api/sealed-ev/load": { status: 202, body: sealedStatus() } });
    const { user } = renderApp("/sealed-ev");
    await user.click(await screen.findByRole("button", { name: "Refresh MTGJSON data" }));
    expect(calls.find((c) => c.method === "POST")?.body).toEqual({ refresh_mtgjson: true });
  });

  it("shows why a load cannot start", async () => {
    server({
      "POST /api/sealed-ev/load": {
        status: 429,
        body: { error: { code: "too_soon", message: "The sealed products were just loaded; try again in 20 s" } },
      },
    });
    const { user } = renderApp("/sealed-ev");
    await user.click(await screen.findByRole("button", { name: "Reload" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("try again in 20 s");
  });

  it("warns about missing or outdated MTGJSON data", async () => {
    const loaded = sealedStatus().loaded!;
    server({
      "GET /api/sealed-ev/status": {
        body: sealedStatus({
          loaded: {
            ...loaded,
            catalog_stale: true,
            missing_sets: 2,
            stale_sets: 1,
            sales_error: "Sales history fetch failed.",
          },
        }),
      },
    });
    renderApp("/sealed-ev");
    expect(await screen.findByText(/the cached product list is used/)).toBeInTheDocument();
    expect(screen.getByText(/2 set files could not be loaded/)).toBeInTheDocument();
    expect(screen.getByText(/1 set file is an older copy/)).toBeInTheDocument();
    expect(screen.getByText(/Sales history fetch failed. The foil sales check/)).toBeInTheDocument();
  });

  it("says when no price tracker is configured", async () => {
    server({ "GET /api/sealed-ev/status": { body: sealedStatus({ configured: false, loaded: null }) } });
    renderApp("/sealed-ev");
    expect(await screen.findByText(/No price tracker is configured/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Load sealed products" })).not.toBeInTheDocument();
  });

  it("sorts on the server and saves the choice", async () => {
    const { calls } = server();
    const { user } = renderApp("/sealed-ev");
    await screen.findByRole("row", { name: /Play Booster Box/ });
    await user.click(within(screen.getByRole("columnheader", { name: /^EV\/pack/ })).getByRole("button"));
    await waitFor(() => expect(rankingCalls(calls).at(-1)?.url).toContain("sort=per_pack&desc=true"));
    expect(screen.getByRole("columnheader", { name: /^EV\/pack/ })).toHaveAttribute("aria-sort", "descending");
    await user.click(within(screen.getByRole("columnheader", { name: /^Product/ })).getByRole("button"));
    await waitFor(() => expect(rankingCalls(calls).at(-1)?.url).toContain("sort=name&desc=false"));
    await waitFor(
      () => expect(calls.filter((c) => c.method === "PUT").at(-1)?.body).toMatchObject({ sort: "name", desc: false }),
      { timeout: 3000 },
    );
  });

  it("filters by kind and text, and recalculates for new settings", async () => {
    const { calls } = server();
    const { user } = renderApp("/sealed-ev");
    await screen.findByRole("row", { name: /Play Booster Box/ });
    await user.selectOptions(screen.getByLabelText("Kind"), "bundle");
    await user.selectOptions(screen.getByLabelText("Card price"), "avg7");
    await user.selectOptions(screen.getByLabelText("Sealed price"), "low");
    await user.click(screen.getByRole("checkbox", { name: "Foil premium only if sold" }));
    await user.click(screen.getByRole("checkbox", { name: "Hide products without EV" }));
    await user.type(screen.getByLabelText("Filter"), "TDM");
    await waitFor(() =>
      expect(rankingCalls(calls).at(-1)?.url).toBe(
        "/api/sealed-ev/ranking?field=avg7&sealed_field=low&cutoff=0.5&foil_needs_sales=false&sort=ratio&desc=true&filter=TDM&kind=bundle&hide_unvalued=true",
      ),
    );
    const kinds = within(screen.getByLabelText("Kind")).getAllByRole("option");
    expect(kinds.map((o) => o.textContent)).toEqual([
      "All kinds",
      "Booster boxes",
      "Booster packs",
      "Bundles",
      "Prerelease kits",
    ]);
  });

  it("refuses an invalid cutoff without asking the server", async () => {
    const { calls } = server();
    const { user } = renderApp("/sealed-ev");
    await screen.findByRole("row", { name: /Play Booster Box/ });
    const before = rankingCalls(calls).length;
    const cutoff = screen.getByLabelText("Bulk cutoff (€)");
    await user.clear(cutoff);
    await user.type(cutoff, "abc");
    expect(cutoff).toHaveAttribute("aria-invalid", "true");
    expect(screen.getByText("Enter a cutoff from 0 to 100.")).toBeInTheDocument();
    await new Promise((resolve) => setTimeout(resolve, 600));
    expect(rankingCalls(calls)).toHaveLength(before);
  });

  it("starts from the user's saved settings", async () => {
    server({
      "GET /api/sealed-ev/settings": { body: sealedSettings({ kind: "booster_box", cutoff: 2, hide_unvalued: true }) },
    });
    renderApp("/sealed-ev");
    expect(await screen.findByLabelText("Kind")).toHaveValue("booster_box");
    expect(screen.getByLabelText("Bulk cutoff (€)")).toHaveValue("2");
    expect(screen.getByRole("checkbox", { name: "Hide products without EV" })).toBeChecked();
  });

  it("is only offered to users with the permission", async () => {
    fakeServer({ "GET /api/auth/me": { body: analyst } });
    renderApp("/sealed-ev");
    expect(await screen.findByRole("heading", { name: "No access" })).toBeInTheDocument();
    expect(screen.getByRole("navigation", { name: "Main" })).not.toHaveTextContent("Sealed EV");
  });

  it("is in the navigation and on the start page", async () => {
    fakeServer({ "GET /api/auth/me": { body: admin } });
    renderApp("/");
    const nav = await screen.findByRole("navigation", { name: "Main" });
    expect(within(nav).getByRole("link", { name: "Sealed EV" })).toHaveAttribute("href", "/sealed-ev");
    expect(screen.getByRole("link", { name: /Sealed EV.*prerelease kits/ })).toBeInTheDocument();
  });

  it("links bundles to their page", async () => {
    server();
    renderApp("/sealed-ev");
    const bundle = await screen.findByRole("row", { name: /Bundle/ });
    expect(within(bundle).getByRole("link")).toHaveAttribute("href", `/sealed-ev/${BUNDLE}`);
  });
});
