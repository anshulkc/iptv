import { TestBed } from "@angular/core/testing";
import { ErrorService } from "../../error.service";
import { MemoryService } from "../../memory.service";
import { ToastService } from "../../toast/toast.service";
import { Download } from "./downloads";
import { DownloadsStore } from "./downloads.store";

const d = (over: Partial<Download>): Download => ({ id: 1, source_id: 1, kind: 1, title: "Film", path: "/x", bytes_done: 0, state: "queued", created_at: 100, ...over });

describe("DownloadsStore", () => {
  let store: DownloadsStore;

  beforeEach(() => {
    TestBed.configureTestingModule({
      providers: [
        { provide: ErrorService, useValue: { handleError: () => undefined } },
        { provide: MemoryService, useValue: { IsContainer: false, AlwaysAskSave: false } },
        { provide: ToastService, useValue: { error: () => undefined } },
      ],
    });
    store = TestBed.inject(DownloadsStore);
    // The summary is asked from the backend, which is not there in a unit test.
    spyOn(store, "refreshSummary").and.resolveTo();
  });

  it("follows changes to one download and finds it by catalogue id", () => {
    store.apply(d({ id: 5, channel_id: 42, state: "queued" }));
    expect(store.of({ id: 42 })?.state).toBe("queued");
    store.apply(d({ id: 5, channel_id: 42, state: "downloading", bytes_done: 10, bytes_total: 100 }));
    expect(store.of({ id: 42 })?.bytes_done).toBe(10);
    expect(store.all().length).toBe(1);
    expect(store.of({ id: 7 })).toBeUndefined();
    expect(store.of(undefined)).toBeUndefined();
  });

  it("asks for the sizes again only when a state changes", () => {
    store.apply(d({ id: 5, state: "downloading", bytes_done: 1 }));
    store.apply(d({ id: 5, state: "downloading", bytes_done: 2 }));
    store.apply(d({ id: 5, state: "done", bytes_done: 3 }));
    expect(store.refreshSummary).toHaveBeenCalledTimes(2);
  });

  it("splits what it holds into the queue and the library", () => {
    store.apply(d({ id: 1, state: "done", title: "A" }));
    store.apply(d({ id: 2, state: "downloading", created_at: 200 }));
    store.apply(d({ id: 3, state: "queued", created_at: 300 }));
    store.apply(d({ id: 4, state: "missing", title: "B" }));
    expect(store.queue().map((download) => download.id)).toEqual([2, 3]);
    expect(store.library().films.map((film) => film.id)).toEqual([1, 4]);
    expect(store.worthShowing()).toBeTrue();
  });

  it("finds an episode's download under the series shown, by season and episode number", () => {
    store.apply(d({ id: 7, kind: 3, title: "The Long Way", series_id: 1218, season_number: 2, episode_num: 3, state: "done" }));
    // Episode rows carry their season's number and no series id.
    const episode = { id: 555, season_number: 2, episode_num: 3, name: "S02 E03" };
    expect(store.of(episode, 1218)?.id).toBe(7);
    expect(store.of(episode, 9999)).toBeUndefined();
    expect(store.of(episode)).toBeUndefined();
    expect(store.of({ ...episode, season_number: 1 }, 1218)).toBeUndefined();
    expect(store.of({ ...episode, episode_num: 4 }, 1218)).toBeUndefined();
  });

  it("falls back on the title only where the season has no number on either side", () => {
    store.apply(d({ id: 8, kind: 3, title: "Special", series_id: 1218, episode_num: 1, state: "done" }));
    expect(store.of({ id: 600, episode_num: 1, name: "Special" }, 1218)?.id).toBe(8);
    expect(store.of({ id: 601, episode_num: 1, name: "Other" }, 1218)).toBeUndefined();
    expect(store.of({ id: 602, season_number: 3, episode_num: 1, name: "Special" }, 1218)).toBeUndefined();
  });

  it("forgets a removed row once, however often it is told", () => {
    store.apply(d({ id: 5, state: "done" }));
    (store.refreshSummary as jasmine.Spy).calls.reset();
    const forget = (store as unknown as { forget(id: number): void }).forget.bind(store);
    forget(5);
    forget(5);
    forget(99);
    expect(store.all().length).toBe(0);
    expect(store.refreshSummary).toHaveBeenCalledTimes(1);
  });

  it("counts the newest download of an item downloaded twice", () => {
    store.apply(d({ id: 1, channel_id: 9, state: "missing", created_at: 10 }));
    store.apply(d({ id: 2, channel_id: 9, state: "done", created_at: 20 }));
    expect(store.of({ id: 9 })?.id).toBe(2);
  });
});
