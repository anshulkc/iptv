import { Component, ChangeDetectionStrategy, inject } from "@angular/core";
import { NgbActiveModal } from "@ng-bootstrap/ng-bootstrap";
import { open, refreshOnIpc } from "../ipc";
import { invoke } from "../ipc";
import { MemoryService } from "../memory.service";
import { FormsModule } from "@angular/forms";

@Component({
    selector: "app-import-modal",
    templateUrl: "./import-modal.component.html",
    styleUrl: "./import-modal.component.css",
    changeDetection: ChangeDetectionStrategy.Eager,
    imports: [FormsModule]
})
export class ImportModalComponent {
  // Zoneless: re-render this view tree after Tauri calls settle (see ipc.ts).
  private readonly ipcRefresh = refreshOnIpc();
  activeModal = inject(NgbActiveModal);
  memory = inject(MemoryService);

  source_id?: number;
  nameOverride?: string;

  async selectFile() {
    const file = await open({
      multiple: false,
      directory: false,
      canCreateDirectories: false,
      title: "Select Fred TV export file",
      filters: [{ name: "extension", extensions: ["otv", "otvg"] }],
    });
    if (file == null) {
      return;
    }
    this.nameOverride = this.nameOverride?.trim();
    if (this.nameOverride == "") this.nameOverride = undefined;
    let fail = await this.memory.tryIPC("Successfully imported file", "Failed to import file", () =>
      invoke("import", { sourceId: this.source_id, path: file, nameOverride: this.nameOverride }),
    );
    this.memory.RefreshSources.next(true);
    if (!fail) this.activeModal.close("close");
  }
}
