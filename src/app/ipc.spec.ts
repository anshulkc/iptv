import { registerView, requestViewRefresh } from "./ipc";

describe("requestViewRefresh", () => {
  it("marks each registered view once, in a later task, however often it is requested", async () => {
    let marks = 0;
    const unregister = registerView({ markForCheck: () => marks++ });
    requestViewRefresh();
    requestViewRefresh();
    await Promise.resolve();
    expect(marks).toBe(0);
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(marks).toBe(1);
    unregister();
  });

  it("runs after the code that awaited the same promise", async () => {
    const order: string[] = [];
    const unregister = registerView({ markForCheck: () => order.push("refresh") });
    const call = Promise.resolve().then(() => {
      requestViewRefresh();
    });
    await call;
    order.push("caller resumed");
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(order).toEqual(["caller resumed", "refresh"]);
    unregister();
  });

  it("stops marking a view once it is unregistered", async () => {
    let marks = 0;
    registerView({ markForCheck: () => marks++ })();
    requestViewRefresh();
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(marks).toBe(0);
  });
});
