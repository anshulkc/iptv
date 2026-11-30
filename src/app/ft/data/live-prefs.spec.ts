import { namesTeam, shortestSpelling, teamsOf } from "./live-prefs.service";

describe("live preferences", () => {
  it("reads the two sides of a match-up", () => {
    expect(teamsOf("GOLDEN STATE WARRIORS @ LA CLIPPERS")).toEqual(["GOLDEN STATE WARRIORS", "LA CLIPPERS"]);
    expect(teamsOf("ARSENAL VS PSG")).toEqual(["ARSENAL", "PSG"]);
    expect(teamsOf("UFC 310 : PANTOJA VS ASAKURA")).toEqual(["PANTOJA", "ASAKURA"]);
    expect(teamsOf("EVENING NEWS")).toEqual([]);
  });

  it("matches a followed team by whole words", () => {
    expect(namesTeam("GOLDEN STATE WARRIORS @ LA CLIPPERS", "WARRIORS")).toBeTrue();
    expect(namesTeam("WARRIORS @ LA CLIPPERS", "GOLDEN STATE WARRIORS")).toBeFalse();
    expect(namesTeam("MAN CITY VS ARSENAL", "MAN")).toBeTrue();
    expect(namesTeam("MANCHESTER UNITED VS ARSENAL", "MAN")).toBeFalse();
  });

  it("follows the shortest spelling that still names the team", () => {
    expect(shortestSpelling("GOLDEN STATE WARRIORS", ["WARRIORS", "GOLDEN STATE WARRIORS", "LA CLIPPERS"])).toBe("WARRIORS");
    expect(shortestSpelling("LA CLIPPERS", ["WARRIORS"])).toBe("LA CLIPPERS");
  });
});
