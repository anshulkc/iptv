import { Download, episodeCode, formatBytes, libraryOf, percentOf, queueOf, sizeLine, stateLabel } from "./downloads";

const d = (over: Partial<Download>): Download => ({ id: 1, source_id: 1, kind: 1, title: "Film", path: "/x", bytes_done: 0, state: "queued", created_at: 100, ...over });

describe("download formatting", () => {
  it("writes sizes in plain units", () => {
    expect(formatBytes(0)).toBe("0 bytes");
    expect(formatBytes(999)).toBe("999 bytes");
    expect(formatBytes(350_000_000)).toBe("350 MB");
    expect(formatBytes(1_400_000_000)).toBe("1.4 GB");
    expect(formatBytes(2_000_000_000)).toBe("2 GB");
    expect(formatBytes(250_000_000_000)).toBe("250 GB");
    expect(formatBytes(undefined)).toBe("");
  });

  it("says how far along, when the total is known", () => {
    expect(percentOf(d({ bytes_done: 420, bytes_total: 1000, state: "downloading" }))).toBe(42);
    expect(percentOf(d({ bytes_done: 420, state: "downloading" }))).toBeNull();
    expect(percentOf(d({ state: "done" }))).toBe(100);
    expect(sizeLine(d({ bytes_done: 350_000_000, bytes_total: 1_400_000_000 }))).toBe("350 MB of 1.4 GB");
    expect(sizeLine(d({ bytes_done: 350_000_000 }))).toBe("350 MB");
  });

  it("names each state in a few words", () => {
    expect(stateLabel(d({ state: "queued" }))).toBe("Queued");
    expect(stateLabel(d({ state: "downloading", bytes_done: 42, bytes_total: 100 }))).toBe("42%");
    expect(stateLabel(d({ state: "downloading" }))).toBe("Downloading");
    expect(stateLabel(d({ state: "paused", paused_reason: "watching" }))).toBe("Paused while watching");
    expect(stateLabel(d({ state: "paused", paused_reason: "user" }))).toBe("Paused");
    expect(stateLabel(d({ state: "done" }))).toBe("Downloaded");
    expect(stateLabel(d({ state: "failed" }))).toBe("Failed");
    expect(stateLabel(d({ state: "missing" }))).toBe("File not found");
    expect(episodeCode(d({ season_number: 2, episode_num: 4 }))).toBe("S2 E4");
    expect(episodeCode(d({}))).toBe("");
  });
});

describe("download lists", () => {
  it("orders the queue: in progress, paused, queued in order, failed", () => {
    const queue = queueOf([
      d({ id: 1, state: "failed", created_at: 1 }),
      d({ id: 2, state: "queued", created_at: 30 }),
      d({ id: 3, state: "queued", created_at: 20 }),
      d({ id: 4, state: "downloading", created_at: 40 }),
      d({ id: 5, state: "done" }),
      d({ id: 6, state: "paused", created_at: 10 }),
    ]);
    expect(queue.map((download) => download.id)).toEqual([4, 6, 3, 2, 1]);
  });

  it("groups the library: films, then episodes by series, season and episode", () => {
    const library = libraryOf([
      d({ id: 1, state: "done", title: "Zebra" }),
      d({ id: 2, state: "missing", title: "Apple" }),
      d({ id: 3, state: "done", kind: 3, title: "E2", series_id: 7, series_title: "Files", season_number: 1, episode_num: 2 }),
      d({ id: 4, state: "done", kind: 3, title: "E1", series_id: 7, series_title: "Files", season_number: 1, episode_num: 1 }),
      d({ id: 5, state: "done", kind: 3, title: "E1", series_id: 7, series_title: "Files", season_number: 2, episode_num: 1 }),
      d({ id: 6, state: "downloading", kind: 3, title: "E9", series_id: 7 }),
    ]);
    expect(library.films.map((film) => film.title)).toEqual(["Apple", "Zebra"]);
    expect(library.series.length).toBe(1);
    expect(library.series[0].title).toBe("Files");
    expect(library.series[0].seasons.map((season) => [season.season, season.episodes.map((episode) => episode.id)])).toEqual([
      [1, [4, 3]],
      [2, [5]],
    ]);
  });
});
