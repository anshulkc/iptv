import { ChangeDetectionStrategy, Component, ElementRef, computed, effect, inject, input, signal, untracked } from "@angular/core";
import { LatestGuard } from "../../home/search-pipeline";
import { invoke } from "../../ipc";
import { EPG } from "../../models/epg";
import { MediaType } from "../../models/mediaType";
import { CatchupDownloadsService } from "../data/catchup-downloads.service";
import { DetailsService } from "../details/details.service";
import { FocusService } from "../focus/focus.service";
import { Item } from "../models";
import { RemindersService } from "../more/reminders.service";
import { PlayerService } from "../player/player.service";
import { NoticeComponent } from "../ui/basics";

type Load = { status: "loading" } | { status: "error" } | { status: "ready"; programmes: EPG[] };

interface Day {
  /** Local midnight, in ms. */
  start: number;
  label: string;
}

const DAY_MS = 86_400_000;

function dayStart(seconds: number): number {
  const date = new Date(seconds * 1000);
  date.setHours(0, 0, 0, 0);
  return date.getTime();
}

function clock(seconds: number): string {
  return new Date(seconds * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false });
}

/**
 * A channel's programme guide, expanded under its line: one day at a time,
 * the programme on now marked, and Play / Download for programmes the
 * provider keeps for catch-up.
 */
@Component({
  selector: "ft-guide-panel",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [NoticeComponent],
  templateUrl: "./guide-panel.component.html",
  host: { class: "ft-ex block", "data-expansion": "" },
})
export class GuidePanelComponent {
  protected downloads = inject(CatchupDownloadsService);
  private details = inject(DetailsService);
  private player = inject(PlayerService);
  private focus = inject(FocusService);
  private host = inject<ElementRef<HTMLElement>>(ElementRef);
  private guard = new LatestGuard();
  /** "Remind me" on programmes that have not started. */
  protected reminders = inject(RemindersService).refreshed();

  /** The channel whose line was expanded. */
  readonly opened = input.required<Item>();
  /** Focus key of that line, to return to on Close. */
  readonly lineKey = input.required<string>();

  protected readonly state = signal<Load>({ status: "loading" });
  private readonly chosenDay = signal<number | null>(null);

  /** The days the guide covers, in order. */
  protected readonly days = computed<Day[]>(() => {
    const state = this.state();
    if (state.status !== "ready") return [];
    const today = dayStart(Date.now() / 1000);
    const starts = [...new Set(state.programmes.map((p) => dayStart(p.start_timestamp)))].sort((a, b) => a - b);
    return starts.map((start) => {
      const offset = Math.round((start - today) / DAY_MS);
      const label =
        offset === 0
          ? "Today"
          : offset === -1
            ? "Yesterday"
            : offset === 1
              ? "Tomorrow"
              : new Date(start).toLocaleDateString([], { weekday: "short", day: "numeric", month: "short" });
      return { start, label };
    });
  });

  /** The day shown: the chosen one, else today, else the first there is. */
  protected readonly day = computed(() => {
    const days = this.days();
    const chosen = this.chosenDay();
    if (chosen != null && days.some((d) => d.start === chosen)) return chosen;
    const today = dayStart(Date.now() / 1000);
    return (days.find((d) => d.start === today) ?? days[0])?.start ?? null;
  });

  protected readonly programmes = computed(() => {
    const state = this.state();
    const day = this.day();
    if (state.status !== "ready" || day == null) return [];
    return state.programmes
      .filter((p) => dayStart(p.start_timestamp) === day)
      .sort((a, b) => a.start_timestamp - b.start_timestamp);
  });

  constructor() {
    effect(() => {
      const channel = this.opened();
      untracked(() => this.load(channel));
    });
  }

  protected async load(channel: Item = this.opened()) {
    const token = this.guard.next();
    this.state.set({ status: "loading" });
    try {
      const programmes = await invoke<EPG[]>("get_epg", { channel });
      if (!this.guard.isCurrent(token)) return;
      this.state.set({ status: "ready", programmes: programmes ?? [] });
      // Start on the day choice, or on Close when the guide is empty.
      requestAnimationFrame(() => {
        const element = this.host.nativeElement;
        if (!element.contains(document.activeElement)) {
          this.focus.focus(element.querySelector<HTMLElement>("[aria-pressed=true]") ?? this.focus.focusables(element)[0]);
        }
      });
    } catch (e) {
      console.error(e);
      if (this.guard.isCurrent(token)) this.state.set({ status: "error" });
    }
  }

  protected time(programme: EPG): string {
    return clock(programme.start_timestamp);
  }

  protected chooseDay(day: Day) {
    this.chosenDay.set(day.start);
  }

  protected canCatchUp(programme: EPG): boolean {
    return !!programme.has_archive && !!programme.timeshift_url;
  }

  protected downloadId(programme: EPG): string {
    return `${this.opened().id}-${programme.epg_id}`;
  }

  protected playCatchUp(programme: EPG) {
    // Not a catalogue entry: it plays, but is not added to the history.
    this.player.play(
      {
        id: -1,
        url: programme.timeshift_url,
        name: programme.title,
        media_type: MediaType.movie,
        favorite: false,
        source_id: this.opened().source_id,
      },
      this.time(programme),
    );
  }

  protected download(programme: EPG) {
    this.downloads.start(this.downloadId(programme), programme.title, {
      id: this.opened().id,
      url: programme.timeshift_url,
      name: programme.title,
      media_type: MediaType.movie,
      favorite: false,
      source_id: this.opened().source_id,
    });
  }

  protected close() {
    this.details.close();
    this.focus.focus(this.focus.byKey(this.lineKey()));
  }
}
