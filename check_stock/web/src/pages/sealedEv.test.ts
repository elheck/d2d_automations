import { describe, expect, it } from "vitest";
import { boosterLabel, formatExpected, formatShare, kindText, sheetLabel } from "./sealedEv";

describe("sealed EV helpers", () => {
  it("names kinds with their subtype", () => {
    expect(kindText("booster_box", "collector")).toBe("Booster box · collector");
    expect(kindText("bundle", "default")).toBe("Bundle");
    expect(kindText("bundle", "gift_bundle")).toBe("Bundle · gift bundle");
    expect(kindText("booster_pack", null)).toBe("Booster pack");
  });

  it("puts MTGJSON's sheet and booster names into words", () => {
    expect(sheetLabel("rareMythic")).toBe("Rare mythic");
    expect(sheetLabel("foilCommon")).toBe("Foil common");
    expect(sheetLabel("dfc2")).toBe("Dfc 2");
    expect(sheetLabel("")).toBe("");
    expect(boosterLabel("play", null)).toBe("Play booster");
    expect(boosterLabel("collectorSample", null)).toBe("Collector sample booster");
    expect(boosterLabel("play", "Play Booster (Japanese)")).toBe("Play Booster (Japanese)");
  });

  it("formats expected copies and shares", () => {
    expect(formatExpected(9)).toBe("9");
    expect(formatExpected(0.75)).toBe("0.75");
    expect(formatExpected(0.004)).toBe("0.0040");
    expect(formatShare(0.853)).toBe("85%");
    expect(formatShare(null)).toBe("—");
  });
});
