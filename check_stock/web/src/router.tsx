// Pages and their addresses. Everything except /login sits inside the app
// layout, which sends visitors without a session to the login page.

import { createRootRoute, createRoute, createRouter, Outlet, type RouterHistory } from "@tanstack/react-router";
import { lazy, type ComponentType } from "react";
import { AppLayout } from "./components/AppLayout";
import { RequirePermission } from "./components/RequirePermission";
import { HomePage } from "./pages/HomePage";
import { LoginPage } from "./pages/LoginPage";
import { NotFoundPage } from "./pages/NotFoundPage";

/**
 * A page loaded on its first visit, as its own file: the start and login
 * pages stay in the main bundle, every other page comes when it is opened
 * (the app layout shows "Loading…" meanwhile).
 */
function page<K extends string>(load: () => Promise<{ [P in K]: ComponentType }>, name: K) {
  return lazy(() => load().then((module) => ({ default: module[name] })));
}

const AccountPage = page(() => import("./pages/AccountPage"), "AccountPage");
const AuditPage = page(() => import("./pages/AuditPage"), "AuditPage");
const BuyHelperPage = page(() => import("./pages/BuyHelperPage"), "BuyHelperPage");
const MispricingPage = page(() => import("./pages/MispricingPage"), "MispricingPage");
const MoversPage = page(() => import("./pages/MoversPage"), "MoversPage");
const PreconEvPage = page(() => import("./pages/PreconEvPage"), "PreconEvPage");
const PreconProductPage = page(() => import("./pages/PreconProductPage"), "PreconProductPage");
const SealedEvPage = page(() => import("./pages/SealedEvPage"), "SealedEvPage");
const SealedProductPage = page(() => import("./pages/SealedProductPage"), "SealedProductPage");
const BinAnalysisPage = page(() => import("./pages/BinAnalysisPage"), "BinAnalysisPage");
const BulkLotsPage = page(() => import("./pages/BulkLotsPage"), "BulkLotsPage");
const RepricingPage = page(() => import("./pages/RepricingPage"), "RepricingPage");
const BinMovesPage = page(() => import("./pages/BinMovesPage"), "BinMovesPage");
const InventoryImportPage = page(() => import("./pages/InventoryImportPage"), "InventoryImportPage");
const PickingPage = page(() => import("./pages/PickingPage"), "PickingPage");
const RestockPage = page(() => import("./pages/RestockPage"), "RestockPage");
const SearchPage = page(() => import("./pages/SearchPage"), "SearchPage");
const StockAnalysisPage = page(() => import("./pages/StockAnalysisPage"), "StockAnalysisPage");
const StockCheckerPage = page(() => import("./pages/StockCheckerPage"), "StockCheckerPage");
const SinglesPage = page(() => import("./pages/SinglesPage"), "SinglesPage");
const UsersPage = page(() => import("./pages/UsersPage"), "UsersPage");

/**
 * Where to go after logging in: only paths inside this app (no `//host`,
 * no other scheme), so the login page cannot be used to send people away.
 */
export function safeRedirect(target: unknown): string | undefined {
  if (typeof target !== "string") return undefined;
  if (!target.startsWith("/") || target.startsWith("//") || target.startsWith("/\\")) return undefined;
  if (target === "/login" || target.startsWith("/login?")) return undefined;
  return target;
}

const rootRoute = createRootRoute({
  component: Outlet,
  notFoundComponent: NotFoundPage,
});

const loginRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/login",
  validateSearch: (search: Record<string, unknown>): { redirect?: string } => {
    const redirect = safeRedirect(search.redirect);
    return redirect ? { redirect } : {};
  },
  component: LoginPage,
});

const appRoute = createRoute({
  getParentRoute: () => rootRoute,
  id: "app",
  component: AppLayout,
});

const homeRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/",
  component: HomePage,
});

const singlesRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/singles",
  component: () => (
    <RequirePermission permission="listing.use">
      <SinglesPage />
    </RequirePermission>
  ),
});

const buyHelperRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/buy-helper",
  component: () => (
    <RequirePermission permission="buy_helper.use">
      <BuyHelperPage />
    </RequirePermission>
  ),
});

const preconRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/precon-ev",
  component: () => (
    <RequirePermission permission="precon_ev.use">
      <PreconEvPage />
    </RequirePermission>
  ),
});

const preconProductRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/precon-ev/$id",
  component: () => (
    <RequirePermission permission="precon_ev.use">
      <PreconProductPage />
    </RequirePermission>
  ),
});

const sealedRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/sealed-ev",
  component: () => (
    <RequirePermission permission="sealed_ev.use">
      <SealedEvPage />
    </RequirePermission>
  ),
});

const sealedProductRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/sealed-ev/$id",
  component: () => (
    <RequirePermission permission="sealed_ev.use">
      <SealedProductPage />
    </RequirePermission>
  ),
});

const restockRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/restock",
  component: () => (
    <RequirePermission permission="analysis.view">
      <RestockPage />
    </RequirePermission>
  ),
});

const moversRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/movers",
  component: () => (
    <RequirePermission permission="analysis.view">
      <MoversPage />
    </RequirePermission>
  ),
});

const mispricingRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/mispricing",
  component: () => (
    <RequirePermission permission="mispricing.view">
      <MispricingPage />
    </RequirePermission>
  ),
});

const stockCheckerRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/stock-checker",
  component: () => (
    <RequirePermission permission="stock_checker.use">
      <StockCheckerPage />
    </RequirePermission>
  ),
});

const pickingRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/picking",
  component: () => (
    <RequirePermission permission="stock_checker.use">
      <PickingPage />
    </RequirePermission>
  ),
});

const searchRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/search",
  component: () => (
    <RequirePermission permission="search.use">
      <SearchPage />
    </RequirePermission>
  ),
});

const bulkLotsRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/bulk-lots",
  component: () => (
    <RequirePermission permission="bulk_lot.build">
      <BulkLotsPage />
    </RequirePermission>
  ),
});

const repricingRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/repricing",
  component: () => (
    <RequirePermission permission="repricing.view">
      <RepricingPage />
    </RequirePermission>
  ),
});

const binsRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/bins",
  component: () => (
    <RequirePermission permission="analysis.view">
      <BinAnalysisPage />
    </RequirePermission>
  ),
});

const binMovesRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/bin-moves",
  component: () => (
    <RequirePermission permission="bins.use">
      <BinMovesPage />
    </RequirePermission>
  ),
});

const inventoryImportRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/inventory-import",
  component: () => (
    <RequirePermission permission="inventory.import">
      <InventoryImportPage />
    </RequirePermission>
  ),
});

const stockAnalysisRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/stock-analysis",
  component: () => (
    <RequirePermission permission="analysis.view">
      <StockAnalysisPage />
    </RequirePermission>
  ),
});

const usersRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/users",
  component: () => (
    <RequirePermission permission="users.manage">
      <UsersPage />
    </RequirePermission>
  ),
});

const auditRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/audit",
  component: () => (
    <RequirePermission permission="audit.view">
      <AuditPage />
    </RequirePermission>
  ),
});

const accountRoute = createRoute({
  getParentRoute: () => appRoute,
  path: "/account",
  component: AccountPage,
});

const routeTree = rootRoute.addChildren([
  loginRoute,
  appRoute.addChildren([
    homeRoute,
    singlesRoute,
    buyHelperRoute,
    preconRoute,
    preconProductRoute,
    sealedRoute,
    sealedProductRoute,
    restockRoute,
    moversRoute,
    mispricingRoute,
    stockAnalysisRoute,
    inventoryImportRoute,
    binsRoute,
    binMovesRoute,
    bulkLotsRoute,
    repricingRoute,
    searchRoute,
    stockCheckerRoute,
    pickingRoute,
    usersRoute,
    auditRoute,
    accountRoute,
  ]),
]);

export function createAppRouter(history?: RouterHistory) {
  return createRouter({ routeTree, history, defaultPreload: false });
}

export type AppRouter = ReturnType<typeof createAppRouter>;

declare module "@tanstack/react-router" {
  interface Register {
    router: AppRouter;
  }
}
