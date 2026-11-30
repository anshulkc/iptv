import { ChangeDetectionStrategy, Component, ElementRef, computed, effect, inject, input, signal, untracked } from "@angular/core";
import { ActivatedRoute } from "@angular/router";
import { FocusService } from "../focus/focus.service";
import { Item, kindOf } from "../models";
import { GroupComponent, LinesSkeletonComponent, NoticeComponent } from "../ui/blocks";
import { titleOf } from "../ui/describe";
import { NavLineComponent } from "../ui/items";
import { useMorePage } from "./more-page";
import { MoreSubjectService } from "./more-subject.service";
import { RestreamService } from "./restream.service";

/**
 * Re-streaming one channel: start and stop, and the addresses to open on the
 * other device. No inputs besides the channel, so it can sit under a line as
 * well as on its own page.
 */
@Component({
  selector: "ft-restream-panel",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [NoticeComponent],
  template: `
    @if (other(); as other) {
      <p class="ft-fix">
        <b>{{ name(other) }}</b> is being re-streamed. Only one channel can be re-streamed at a time.
      </p>
      <div class="ft-acts">
        <button type="button" data-f data-k="rsstop" class="ft-act ft-act-warn" [attr.aria-disabled]="restream.state() === 'stopping'" (click)="restream.stop()">
          {{ restream.state() === "stopping" ? "Stopping…" : "Stop re-streaming it" }}
        </button>
      </div>
    } @else {
      @switch (restream.state()) {
        @case ("idle") {
          <p class="ft-help">
            Re-streaming receives this channel once, here, and passes it on. Another device can then watch it from this computer without a second connection to your provider.
          </p>
          <div class="ft-acts ft-acts-end">
            <button type="button" data-f data-k="rsstart" class="ft-act ft-act-pri ft-act-big" (click)="start()">Start re-streaming</button>
          </div>
        }
        @case ("starting") {
          <p class="rs-state" role="status"><span class="ft-st" data-tone="soon">Starting…</span><span>Waiting for the first seconds of the stream.</span></p>
          <div class="ft-acts ft-acts-end">
            <button type="button" data-f data-k="rsstop" class="ft-act" (click)="restream.stop()">Cancel</button>
          </div>
        }
        @default {
          <p class="rs-state" role="status">
            <span class="ft-st" data-tone="live">{{ restream.state() === "stopping" ? "Stopping…" : "On air" }}</span>
            <span>Open one of these addresses in a player on the other device.</span>
          </p>
          <ul class="rs-list">
            @for (entry of restream.addresses(); track entry.address) {
              <li class="rs-addr">
                <code class="ft-raw rs-code">{{ entry.address }}</code>
                <span class="ft-help rs-reach">{{ entry.reach === "home" ? "On your home network" : "From the internet, if your router forwards the port" }}</span>
                <span class="ft-acts rs-acts">
                  <button type="button" data-f [attr.data-k]="'rscopy' + $index" class="ft-act" [attr.aria-label]="'Copy ' + entry.address" (click)="restream.copy(entry.address)">Copy</button>
                  <button type="button" data-f [attr.data-k]="'rsfile' + $index" class="ft-act" [attr.aria-label]="'Save a file for ' + entry.address" (click)="restream.share(entry.address)">Save as a file…</button>
                </span>
              </li>
            } @empty {
              <li class="ft-fix">This computer reported no network address.</li>
            }
          </ul>
          <p class="ft-help">A saved file is imported into a custom list in Fred TV on the other device. A file with a home-network address only works on that network.</p>
          <div class="ft-acts ft-acts-end">
            <button type="button" data-f data-k="rswatch" class="ft-act" [attr.aria-disabled]="restream.watching()" (click)="restream.watch()">{{ restream.watching() ? "Playing here…" : "Watch here" }}</button>
            <button type="button" data-f data-k="rsstop" class="ft-act ft-act-warn" [attr.aria-disabled]="restream.state() === 'stopping'" (click)="restream.stop()">Stop re-streaming</button>
          </div>
        }
      }
      @if (restream.networkFailed()) {
        <ft-notice k="rsnet" message="This computer's network addresses could not be read." (retry)="restream.loadNetwork()" />
      } @else if (restream.network(); as network) {
        <p class="ft-help rs-port">Port {{ network.port }}. Change it in Settings, Advanced.</p>
      }
    }
  `,
  styles: `
    .rs-state {
      display: flex;
      flex-wrap: wrap;
      align-items: baseline;
      gap: 0.2rem 0.9rem;
      margin-bottom: 0.6rem;
      color: var(--ft-mut);
      font-size: 0.86rem;
    }
    .rs-list {
      margin: 0 0 0.7rem;
      padding: 0;
      list-style: none;
    }
    .rs-addr {
      display: grid;
      grid-template-columns: minmax(0, 1fr) auto;
      align-items: baseline;
      column-gap: 1.2rem;
      padding: 0.45rem 0;
      box-shadow: inset 0 -1px 0 var(--ft-rule);
    }
    .rs-code {
      margin: 0;
      color: var(--ft-ink);
      font-size: 0.86rem;
      user-select: all;
    }
    .rs-reach {
      grid-column: 1;
    }
    .rs-acts {
      grid-column: 2;
      grid-row: 1 / span 2;
      margin: 0;
      font-size: 0.86rem;
    }
    .rs-port {
      margin-top: 0.9rem;
    }
    @media (max-width: 34rem) {
      .rs-addr {
        grid-template-columns: minmax(0, 1fr);
      }
      .rs-acts {
        grid-column: 1;
        grid-row: auto;
      }
    }
  `,
  host: { class: "block" },
})
export class RestreamPanelComponent {
  protected restream = inject(RestreamService);
  /** The channel this panel is about. */
  readonly channel = input.required<Item>();

  /** Another channel that is on air, which this one would have to replace. */
  protected readonly other = computed(() => {
    const active = this.restream.channel();
    return this.restream.state() !== "idle" && active && active.id !== this.channel().id ? active : null;
  });

  /** The control to be on in each state: what the user most likely does next. */
  private readonly mainKey = computed(() => {
    if (this.other()) return "rsstop";
    const state = this.restream.state();
    if (state === "idle") return "rsstart";
    if (state === "starting") return "rsstop";
    return this.restream.addresses().length ? "rscopy0" : "rsstop";
  });

  constructor() {
    if (!this.restream.network()) this.restream.loadNetwork();
    const focus = inject(FocusService);
    const host = inject<ElementRef<HTMLElement>>(ElementRef).nativeElement;
    // Each state replaces the controls of the one before; focus follows to the new main control.
    effect(() => {
      const key = this.mainKey();
      untracked(() => {
        let tries = 0;
        const attempt = () => {
          const active = document.activeElement as HTMLElement | null;
          const page = host.closest("ft-restream-page") ?? host;
          // Not while the user is somewhere else (the search line, the pane).
          if (active && active !== document.body && active.isConnected && !page.contains(active)) return;
          const control = focus.byKey(key, host);
          if (control) focus.focus(control);
          else if (++tries < 12) requestAnimationFrame(attempt);
        };
        requestAnimationFrame(attempt);
      });
    });
  }

  protected name(item: Item): string {
    return titleOf(item);
  }

  protected start() {
    this.restream.start(this.channel());
  }
}

/** The re-stream panel as a page of its own, reached from a channel's menu or the preview pane. */
@Component({
  selector: "ft-restream-page",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [GroupComponent, NavLineComponent, LinesSkeletonComponent, NoticeComponent, RestreamPanelComponent],
  template: `
    <ft-group label="Re-stream" [sub]="restream.isActive(channel()) && restream.state() === 'running' ? 'on air' : ''">
      <button ftNav k="bk" (click)="page.back()">← Back</button>
      @switch (status()) {
        @case ("loading") {
          <ft-lines-skeleton [count]="2" />
        }
        @case ("missing") {
          <ft-notice message="This channel could not be found. Open Re-stream from a channel's menu." retryLabel="Back" (retry)="page.back()" />
        }
        @default {
          <h1 class="ft-title rs-title">{{ title() }}</h1>
          <ft-restream-panel [channel]="channel()!" />
        }
      }
    </ft-group>
  `,
  styles: `
    .rs-title {
      margin: 0.4rem 0 1rem;
      border-bottom: 0;
      font-size: clamp(1.4rem, 2.6vw, 2rem);
    }
  `,
  host: { class: "block", "(keydown)": "page.onKey($event)" },
})
export class RestreamPageComponent {
  private subject = inject(MoreSubjectService);
  protected restream = inject(RestreamService);
  protected readonly page = useMorePage();

  protected readonly channel = signal<Item | null>(null);
  protected readonly status = signal<"loading" | "ready" | "missing">("loading");
  protected readonly title = computed(() => {
    const channel = this.channel();
    return channel ? titleOf(channel) : "";
  });

  constructor() {
    this.load(Number(inject(ActivatedRoute).snapshot.paramMap.get("id")));
  }

  private async load(id: number) {
    try {
      // The channel on air is known without asking.
      const active = this.restream.channel();
      const channel = active?.id === id ? active : await this.subject.get(id);
      if (channel && kindOf(channel) === "live") {
        this.channel.set(channel);
        this.status.set("ready");
        return;
      }
    } catch (e) {
      console.error(e);
    }
    this.status.set("missing");
  }
}
