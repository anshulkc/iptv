import { TestBed } from "@angular/core/testing";
import { provideRouter } from "@angular/router";
import { AppComponent } from "./app.component";
import { ToastService } from "./toast/toast.service";

describe("AppComponent", () => {
  beforeEach(async () => {
    await TestBed.configureTestingModule({
      imports: [AppComponent],
      providers: [provideRouter([])],
    }).compileComponents();
  });

  it("creates the app shell with a router outlet", async () => {
    const fixture = TestBed.createComponent(AppComponent);
    await fixture.whenStable();
    expect(fixture.componentInstance).toBeTruthy();
    expect(fixture.nativeElement.querySelector("router-outlet")).not.toBeNull();
  });

  it("shows no download manager while nothing is downloading", async () => {
    const fixture = TestBed.createComponent(AppComponent);
    await fixture.whenStable();
    expect(fixture.nativeElement.querySelector("app-download-manager")).toBeNull();
  });

  it("renders toasts raised anywhere in the app", async () => {
    const fixture = TestBed.createComponent(AppComponent);
    TestBed.inject(ToastService).success("Saved");
    await fixture.whenStable();
    const toast = fixture.nativeElement.querySelector(".app-toast-success") as HTMLElement;
    expect(toast?.textContent?.trim()).toBe("Saved");
  });
});
