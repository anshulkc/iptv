import { PagedWindow } from "./paged-window";

describe("PagedWindow", () => {
  const page = (n: number, size = 10) => Array.from({ length: size }, (_, i) => n * size + i);

  it("reports which pages a range needs", () => {
    const window = new PagedWindow<number>(10, 4);
    expect(window.missing(0, 10)).toEqual([0]);
    expect(window.missing(5, 25)).toEqual([0, 1, 2]);
    expect(window.missing(20, 21)).toEqual([2]);
  });

  it("does not ask twice for a page that is loaded or on its way", () => {
    const window = new PagedWindow<number>(10, 4);
    window.markLoading(0);
    window.store(1, page(1));
    expect(window.missing(0, 30)).toEqual([2]);
    window.markFailed(0);
    expect(window.missing(0, 30)).toEqual([0, 2]);
  });

  it("returns items by index once their page is stored", () => {
    const window = new PagedWindow<number>(10, 4);
    expect(window.get(12)).toBeUndefined();
    window.store(1, page(1));
    expect(window.get(12)).toBe(12);
    expect(window.get(9)).toBeUndefined();
  });

  it("keeps a bounded number of pages, dropping the farthest", () => {
    const window = new PagedWindow<number>(10, 3);
    for (const n of [0, 1, 2]) window.store(n, page(n));
    window.store(10, page(10));
    expect(window.loadedPages).toBe(3);
    expect(window.get(0)).toBeUndefined();
    expect(window.get(105)).toBe(105);
    expect(window.get(25)).toBe(25);
  });
});
