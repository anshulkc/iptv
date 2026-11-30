import { Injectable, signal } from "@angular/core";
import { Channel } from "../../models/channel";

/** Which film or series the details sheet shows, if any. */
@Injectable({ providedIn: "root" })
export class DetailsService {
  private readonly current = signal<Channel | null>(null);
  readonly detail = this.current.asReadonly();
  /** `data-k` of the control that opened the sheet, to return focus to. */
  openerKey: string | null = null;

  open(channel: Channel, key?: string) {
    this.openerKey = key ?? (document.activeElement as HTMLElement | null)?.dataset?.["k"] ?? null;
    this.current.set(channel);
  }

  close() {
    this.current.set(null);
  }
}
