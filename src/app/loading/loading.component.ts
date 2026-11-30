import { Component, OnDestroy, OnInit, ChangeDetectionStrategy, input, signal } from "@angular/core";

@Component({
    selector: "app-loading",
    templateUrl: "./loading.component.html",
    styleUrl: "./loading.component.css",
    changeDetection: ChangeDetectionStrategy.Eager
})
export class LoadingComponent implements OnInit, OnDestroy {
  readonly center = input<boolean>(false);
  count = 0;
  texts: string[] = ["Consider donating to Fred TV", "Loading your channels..."];

  readonly currentText = signal("");
  private timer?: ReturnType<typeof setInterval>;

  ngOnInit() {
    this.displayRandomText();
    this.timer = setInterval(() => this.displayRandomText(), 3500);
  }

  ngOnDestroy() {
    clearInterval(this.timer);
  }

  displayRandomText() {
    if (this.count == this.texts.length) this.count = 0;
    this.currentText.set(this.texts[this.count++]);
  }
}
