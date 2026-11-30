import { refreshOnIpc } from "../ipc";
import { Component, ChangeDetectionStrategy, inject } from "@angular/core";
import { NgbActiveModal } from "@ng-bootstrap/ng-bootstrap";
import { MemoryService } from "../memory.service";
import { open } from "@tauri-apps/plugin-shell";

@Component({
    selector: "app-whats-new-modal",
    templateUrl: "./whats-new-modal.component.html",
    styleUrl: "./whats-new-modal.component.css",
    changeDetection: ChangeDetectionStrategy.Eager,
    standalone: false
})
export class WhatsNewModalComponent {
  // Zoneless: re-render this view tree after Tauri calls settle (see ipc.ts).
  private readonly ipcRefresh = refreshOnIpc();
  private activeModal = inject(NgbActiveModal);
  memory = inject(MemoryService);

  content?: string;

  close() {
    this.memory.updateVersion();
    this.activeModal.close("Cross click");
  }

  openDonate() {
    open("https://github.com/Fredolx/open-tv/discussions/69");
  }
}
