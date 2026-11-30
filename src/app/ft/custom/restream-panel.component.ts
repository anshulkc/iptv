import { ChangeDetectionStrategy, Component, ElementRef, computed, effect, inject, input, signal, untracked } from "@angular/core";
import { writeText } from "../../ipc";
import { ToastService } from "../../toast/toast.service";
import { DetailsService } from "../details/details.service";
import { FocusService } from "../focus/focus.service";
import { Item } from "../models";
import { messageOf } from "./custom-panel";
import { RestreamService, restreamAddress } from "./restream.service";

interface Address {
  host: string;
  label: string;
  url: string;
}

/**
 * Re-streaming a live channel, expanded under its line: start and stop, the
 * address to open on another device, and a file to send to someone.
 */
@Component({
  selector: "ft-restream-panel",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @let phase = service.phase();
    <p class="ft-lbl ft-lbl-first">Re-stream</p>
    @if (other()) {
      <p class="ft-fix">
        Already re-streaming <b>{{ service.channel()?.name }}</b>. Only one channel can be re-streamed at a time.
      </p>
      <div class="ft-acts">
        <button type="button" data-f data-k="rs-stop" class="ft-act ft-act-warn" [disabled]="phase === 'stopping'" (click)="service.stop()">
          {{ phase === "stopping" ? "Stopping…" : "Stop it" }}
        </button>
        <button type="button" data-f data-k="x" class="ft-act" (click)="close()">Close</button>
      </div>
    } @else {
      @switch (phase) {
        @case ("idle") {
          <p class="ft-fix">
            Share this channel with other devices on your network when your provider allows one connection only. Starting it
            opens a small web server on port {{ port() }}.
          </p>
          @if (service.networkError()) {
            <p class="ft-err" role="alert">The network address could not be read: {{ service.networkError() }}</p>
          }
          <div class="ft-acts">
            <button type="button" data-f data-k="rs-start" class="ft-btn-pri" (click)="start()">Start re-streaming</button>
            <button type="button" data-f data-k="x" class="ft-act" (click)="close()">Close</button>
          </div>
        }
        @case ("starting") {
          <p class="ft-fix" role="status">Starting…</p>
          <div class="ft-acts">
            <button type="button" data-f data-k="rs-stop" class="ft-act" (click)="service.stop()">Cancel</button>
            <button type="button" data-f data-k="x" class="ft-act" (click)="close()">Close</button>
          </div>
        }
        @case ("failed") {
          <div class="ft-notice" role="alert">
            <span>Re-streaming did not start: {{ service.error() }}</span>
            <button type="button" data-f data-k="rs-retry" class="ft-act" (click)="start()">Try again</button>
          </div>
          <div class="ft-acts">
            <button type="button" data-f data-k="x" class="ft-act" (click)="close()">Close</button>
          </div>
        }
        @default {
          <p class="ft-fix" role="status">
            @if (phase === "stopping") {
              Stopping…
            } @else {
              Running. Open this address on another device, in any player that plays HLS.
            }
          </p>
          <div class="ft-opts ft-opts-col" role="radiogroup" aria-label="Address to share">
            @for (address of addresses(); track address.host) {
              <button type="button" role="radio" data-f [attr.data-k]="'rs-a-' + address.host" class="ft-pick" [attr.aria-checked]="address.host === chosen()" (click)="chosenHost.set(address.host)">
                <u></u>
                <span class="ft-rs-url">{{ address.url }}</span>
                <small>{{ address.label }}</small>
              </button>
            }
          </div>
          @if (service.problem()) {
            <p class="ft-err" role="alert">{{ service.problem() }}</p>
          }
          <div class="ft-acts">
            <button type="button" data-f data-k="rs-copy" class="ft-btn-pri" [disabled]="phase === 'stopping'" (click)="copy()">Copy address</button>
            <button type="button" data-f data-k="rs-watch" class="ft-act" [disabled]="phase === 'stopping'" (click)="service.watch()">Watch here</button>
            <button type="button" data-f data-k="rs-share" class="ft-act" [disabled]="phase === 'stopping'" (click)="share()">Save a share file…</button>
            <button type="button" data-f data-k="rs-stop" class="ft-act ft-act-warn" [disabled]="phase === 'stopping'" (click)="service.stop()">
              {{ phase === "stopping" ? "Stopping…" : "Stop" }}
            </button>
            <button type="button" data-f data-k="x" class="ft-act" (click)="close()">Close</button>
          </div>
          <p class="ft-help">
            A share file adds this stream to a custom list in Fred TV on someone else's device. Choose the address that
            device can reach: the first on your network, the last from outside it.
          </p>
        }
      }
    }
  `,
  styles: `
    .ft-lbl-first {
      margin-top: 0;
    }
    .ft-rs-url {
      font: 0.86rem/1.5 var(--ft-mono);
      overflow-wrap: anywhere;
    }
    .ft-help {
      max-width: 34rem;
      margin-top: 0.6rem;
    }
  `,
  host: { class: "ft-ex block", "data-expansion": "" },
})
export class RestreamPanelComponent {
  protected service = inject(RestreamService);
  private details = inject(DetailsService);
  private focus = inject(FocusService);
  private toast = inject(ToastService);
  private host = inject<ElementRef<HTMLElement>>(ElementRef);

  readonly opened = input.required<Item>();
  readonly lineKey = input.required<string>();

  protected readonly chosenHost = signal<string | null>(null);
  protected readonly port = computed(() => this.service.network()?.port ?? 3000);
  /** Something else is being re-streamed. */
  protected readonly other = computed(() => {
    const busy = this.service.phase() !== "idle" && this.service.phase() !== "failed";
    return busy && this.service.channel()?.id !== this.opened().id;
  });
  protected readonly addresses = computed<Address[]>(() => {
    const network = this.service.network();
    if (!network) return [];
    const wan = network.wan_ip as unknown as string | string[];
    const wans = (Array.isArray(wan) ? wan : [wan]).filter((host) => !!host);
    return [
      ...network.local_ips.map((host) => ({ host, label: "on your network", url: restreamAddress(host, network.port) })),
      ...wans.map((host) => ({ host, label: "from the internet", url: restreamAddress(host, network.port) })),
    ];
  });
  protected readonly chosen = computed(() => {
    const addresses = this.addresses();
    const host = this.chosenHost();
    return addresses.find((a) => a.host === host)?.host ?? addresses[0]?.host ?? null;
  });

  constructor() {
    this.service.loadNetwork();
    // Focus goes to the main action of whatever the panel shows.
    effect(() => {
      this.service.phase();
      this.opened();
      untracked(() =>
        requestAnimationFrame(() => {
          const element = this.host.nativeElement;
          const active = document.activeElement as HTMLButtonElement | null;
          // Keep focus where it is, unless its button went away or is now disabled.
          if (active && element.contains(active) && active.isConnected && !active.disabled) return;
          this.focus.focus(this.focus.byKey("rs-copy", element) ?? this.focus.focusables(element)[0]);
        }),
      );
    });
  }

  protected start() {
    this.service.start(this.opened());
  }

  protected async copy() {
    const url = this.addresses().find((a) => a.host === this.chosen())?.url;
    if (!url) return;
    try {
      await writeText(url);
      this.toast.success("Address copied");
    } catch (e) {
      this.service.problem.set(messageOf(e));
    }
  }

  protected share() {
    const url = this.addresses().find((a) => a.host === this.chosen())?.url;
    if (url) this.service.share(this.opened(), url);
  }

  protected close() {
    const key = this.lineKey();
    this.details.close();
    requestAnimationFrame(() => this.focus.focus(this.focus.byKey(key)));
  }
}
