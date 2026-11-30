import { TestBed } from "@angular/core/testing";
import { ToastService } from "./toast.service";

describe("ToastService", () => {
  let toasts: ToastService;

  beforeEach(() => {
    toasts = TestBed.inject(ToastService);
  });

  afterEach(() => {
    for (const toast of toasts.toasts()) toasts.dismiss(toast.id);
  });

  it("lists the newest toast first", () => {
    toasts.info("first");
    toasts.error("second");
    expect(toasts.toasts().map((toast) => [toast.kind, toast.message])).toEqual([
      ["error", "second"],
      ["info", "first"],
    ]);
  });

  it("tells the caller when its toast is clicked, then removes it", () => {
    let taps = 0;
    toasts.error("failed").onTap.subscribe(() => taps++);
    const id = toasts.toasts()[0].id;
    toasts.tap(id);
    expect(taps).toBe(1);
    expect(toasts.toasts().length).toBe(0);
  });

  it("does not report a tap when a toast is only dismissed", () => {
    let taps = 0;
    toasts.success("done").onTap.subscribe(() => taps++);
    toasts.dismiss(toasts.toasts()[0].id);
    expect(taps).toBe(0);
    expect(toasts.toasts().length).toBe(0);
  });
});
