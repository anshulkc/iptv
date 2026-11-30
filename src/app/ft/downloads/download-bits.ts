import { ChangeDetectionStrategy, Component, computed, inject, input } from "@angular/core";
import { Router } from "@angular/router";
import { Channel } from "../../models/channel";
import { stateLabel } from "./downloads";
import { DownloadsStore } from "./downloads.store";

/**
 * The small mark on an item that is downloaded or on its way: an arrow and
 * a word ("Downloaded", "42%", "Queued"), so it reads without colour.
 * Nothing is drawn for an item that has no download.
 *
 * Usage: <ft-dl-mark [item]="item" />
 */
@Component({
  selector: "ft-dl-mark",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (download(); as d) {
      <span class="ft-dl" [attr.data-state]="d.state"><i aria-hidden="true">↓</i>{{ label() }}</span>
    }
  `,
  host: { class: "contents" },
})
export class DownloadMarkComponent {
  private store = inject(DownloadsStore);
  readonly item = input.required<Channel>();
  /** Say what it means, where there is room: "Downloaded · plays offline". */
  readonly long = input(false);
  protected readonly download = computed(() => this.store.of(this.item()));
  protected readonly label = computed(() => {
    const download = this.download()!;
    const label = stateLabel(download);
    return this.long() && download.state === "done" ? `${label} · plays offline` : label;
  });
}

/**
 * "Download" for one film or episode, as a quiet link; once it is queued
 * its state stands in the link's place, and a failure offers Retry.
 *
 * Usage: <ft-dl-control [item]="episode" k="ed" />
 */
@Component({
  selector: "ft-dl-control",
  changeDetection: ChangeDetectionStrategy.OnPush,
  // One button throughout, so focus stays on it when "Download" turns into its state.
  template: `
    @if (download()?.state === "failed") {
      <span class="ft-dl" data-state="failed" [title]="download()!.error ?? ''">Failed</span>
    }
    <button
      type="button"
      data-f
      [attr.data-k]="key()"
      [class]="plain() ? 'ft-act ft-act-quiet' : 'ft-dl ft-dl-link'"
      [attr.data-state]="plain() ? null : download()!.state"
      [attr.title]="plain() ? null : 'Show in Downloads'"
      (click)="act()"
    >
      @if (!plain()) {
        <i aria-hidden="true">↓</i>
      }
      {{ label() }}
    </button>
  `,
  host: { class: "ft-dl-ctl" },
})
export class DownloadControlComponent {
  protected store = inject(DownloadsStore);
  private router = inject(Router);
  readonly item = input.required<Channel>();
  /** Focus key prefix. */
  readonly k = input.required<string>();
  /** For an episode: the provider's id of the series it is listed under. */
  readonly seriesId = input<number | null>(null);
  protected readonly key = computed(() => this.k() + this.item().id);
  protected readonly download = computed(() => this.store.of(this.item(), this.seriesId()));
  /** Drawn as a link to act on ("Download", "Retry") rather than as a state. */
  protected readonly plain = computed(() => !this.download() || this.download()!.state === "failed");
  protected readonly label = computed(() => {
    const download = this.download();
    if (!download) return "Download";
    return download.state === "failed" ? "Retry" : stateLabel(download);
  });

  protected act() {
    const download = this.download();
    if (!download) this.store.enqueue(this.item());
    else if (download.state === "failed") this.store.retry(download);
    else this.router.navigateByUrl("/downloads");
  }
}
