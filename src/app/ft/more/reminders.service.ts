import { Injectable, inject, signal } from "@angular/core";
import { ErrorService } from "../../error.service";
import { invoke } from "../../ipc";
import { MemoryService } from "../../memory.service";
import { EPG } from "../../models/epg";
import { canRemind, reminderOf } from "./reminders";

/**
 * Programme reminders: the programmes the user asked to be told about when
 * they start. The backend keeps the list and shows the notification.
 */
@Injectable({ providedIn: "root" })
export class RemindersService {
  private memory = inject(MemoryService);
  private error = inject(ErrorService);
  private readonly ids = signal<ReadonlySet<string>>(new Set());
  /** The programme whose reminder is being changed. */
  readonly busy = signal<string | null>(null);

  /** Reads the reminders again (the backend drops them as they fire) and returns the service. */
  refreshed(): this {
    this.load();
    return this;
  }

  private async load() {
    try {
      this.ids.set(new Set(await invoke<string[]>("get_epg_ids")));
    } catch (e) {
      // The guide works without them.
      console.error(e);
    }
  }

  /** Whether the toggle is shown for this programme. */
  offered(programme: EPG): boolean {
    return canRemind(programme, Date.now() / 1000, this.memory.trayEnabled);
  }

  isOn(programme: EPG): boolean {
    return this.ids().has(programme.epg_id);
  }

  async toggle(programme: EPG, channelName: string): Promise<void> {
    if (this.busy() != null) return;
    const on = this.isOn(programme);
    this.busy.set(programme.epg_id);
    try {
      if (on) await invoke<void>("remove_epg", { epgId: programme.epg_id });
      else await invoke<void>("add_epg", { epg: reminderOf(programme, channelName) });
      const next = new Set(this.ids());
      if (on) next.delete(programme.epg_id);
      else next.add(programme.epg_id);
      this.ids.set(next);
    } catch (e) {
      this.error.handleError(e, on ? "Could not remove the reminder" : "Could not set the reminder");
    } finally {
      this.busy.set(null);
    }
    await this.load();
  }
}
