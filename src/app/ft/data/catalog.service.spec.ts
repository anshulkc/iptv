import { MediaType } from "../../models/mediaType";
import { MediaKind, SearchGroup } from "../models";
import { describeCategory, pickTopResult } from "./catalog.service";

const group = (...names: string[]): SearchGroup => ({
  items: names.map((name, id) => ({ id, name })),
  total: names.length,
  totalIsLowerBound: false,
});
const groups = (live: string[], movie: string[], series: string[]): Record<MediaKind, SearchGroup> => ({
  live: group(...live),
  movie: group(...movie),
  series: group(...series),
});

describe("pickTopResult", () => {
  it("prefers the name that equals the query", () => {
    const top = pickTopResult("harbor", groups(["Harbor Sports 1"], ["Harbor"], []));
    expect(top?.name).toBe("Harbor");
  });

  it("prefers a name starting with the query over one containing it", () => {
    const top = pickTopResult("long tide", groups(["The Long Tide Channel"], ["Long Tide Rising"], []));
    expect(top?.name).toBe("Long Tide Rising");
  });

  it("takes the live channel when kinds tie", () => {
    const top = pickTopResult("news", groups(["News One"], ["News of the World"], ["News Room"]));
    expect(top?.name).toBe("News One");
  });

  it("returns nothing without results", () => {
    expect(pickTopResult("zzz", groups([], [], []))).toBeUndefined();
  });
});

describe("describeCategory", () => {
  it("takes the kind with most items and sums the counts", () => {
    const counts = [
      { group_id: 7, media_type: MediaType.movie, count: 120 },
      { group_id: 7, media_type: MediaType.livestream, count: 3 },
      { group_id: 8, media_type: MediaType.serie, count: 50 },
    ];
    expect(describeCategory({ id: 7, name: "Action" }, counts)).toEqual({
      id: 7,
      name: "Action",
      kind: "movie",
      count: 123,
    });
  });

  it("leaves kind and count out when the category is unknown", () => {
    expect(describeCategory({ id: 9, name: "Other" }, [])).toEqual({
      id: 9,
      name: "Other",
      kind: undefined,
      count: undefined,
    });
  });
});
