import { ChangeDetectionStrategy, Component, OnDestroy, OnInit, signal } from "@angular/core";
import { HlmButtonImports } from "@spartan-ng/helm/button";
import { HlmInputImports } from "@spartan-ng/helm/input";
import { HlmKbdImports } from "@spartan-ng/helm/kbd";
import { HlmSkeletonImports } from "@spartan-ng/helm/skeleton";
import { HlmSwitchImports } from "@spartan-ng/helm/switch";

/**
 * Developer page at /ui-kit. It shows the design tokens and a few spartan/ui
 * components so the Tailwind setup can be checked by eye. It is not linked
 * from the app and is loaded only when that route is opened.
 */
@Component({
  selector: "app-ui-kit",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [HlmButtonImports, HlmInputImports, HlmKbdImports, HlmSkeletonImports, HlmSwitchImports],
  templateUrl: "./ui-kit.component.html",
})
export class UiKitComponent implements OnInit, OnDestroy {
  readonly colors = [
    "bg", "panel", "raise", "raise-2", "line", "text", "mut", "dim", "acc", "acc-ink", "live",
  ];
  readonly type = [
    { name: "ft-h1", cls: "text-ft-h1", sample: "Continue watching" },
    { name: "ft-h2", cls: "text-ft-h2", sample: "Recently added movies" },
    { name: "ft-search", cls: "text-ft-search", sample: "Search channels, movies, series" },
    { name: "ft-body", cls: "text-ft-body", sample: "FR - TF1 HEVC" },
    { name: "ft-meta", cls: "text-ft-meta text-ft-mut", sample: "164,212 titles" },
    { name: "ft-sub", cls: "text-ft-sub text-ft-mut", sample: "Journal de 20h · until 20:45" },
    { name: "ft-hint", cls: "text-ft-hint text-ft-dim", sample: "Enter to play · Esc to close" },
    { name: "ft-label", cls: "text-ft-label uppercase text-ft-dim", sample: "Categories" },
  ];
  readonly radii = ["kbd", "art", "card", "field", "pop"];
  readonly clicks = signal(0);

  ngOnInit() {
    // What the new shell will do: switch the page to the new look.
    document.documentElement.classList.add("ft", "dark");
  }

  ngOnDestroy() {
    document.documentElement.classList.remove("ft", "dark");
  }
}
