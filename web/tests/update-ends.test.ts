import { describe, expect, it } from "vitest";
import { UpdateEnds } from "../src/lib/update-ends";

describe("UpdateEnds", () => {
  it("lets an Update end through once while one event is handled, whoever asks first", () => {
    const ends = new UpdateEnds();
    ends.during(() => {
      expect(ends.first("s", "media", "Failed")).toBe(true);
      expect(ends.first("s", "media", "Failed")).toBe(false);
      expect(ends.first("s", "media", "Cancelled")).toBe(true);
      expect(ends.first("s", "docs", "Failed")).toBe(true);
      expect(ends.first(null, "media", "Failed")).toBe(true);
    });
  });

  it("forgets the ends when the work is over, also when it throws", () => {
    const ends = new UpdateEnds();
    ends.during(() => ends.first("s", "media", "Failed"));
    ends.during(() => expect(ends.first("s", "media", "Failed")).toBe(true));
    expect(() =>
      ends.during(() => {
        ends.first("s", "media", "Failed");
        throw new Error("x");
      }),
    ).toThrow("x");
    expect(ends.first("s", "media", "Failed")).toBe(true);
  });

  it("returns what the work returns", () => {
    expect(new UpdateEnds().during(() => 7)).toBe(7);
  });
});
