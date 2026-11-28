import "@testing-library/jest-dom/vitest";
import { cleanup, configure } from "@testing-library/react";
import { afterEach } from "vitest";
import { resetSeenVersion } from "../inventoryVersion";

// The first render of a whole page can take over a second on a busy machine
// (CI, or a build running alongside); findBy… and waitFor wait up to 3 s.
configure({ asyncUtilTimeout: 3000 });

// jsdom has no blob URLs; download tests spy on these (never replace the
// global `URL`: loading a page on its first visit needs the real one).
if (!("createObjectURL" in URL)) {
  Object.assign(URL, { createObjectURL: () => "blob:test", revokeObjectURL: () => undefined });
}

afterEach(() => {
  cleanup();
  resetSeenVersion();
});
