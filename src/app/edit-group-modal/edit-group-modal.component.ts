import { Component, OnInit, ChangeDetectionStrategy, inject } from '@angular/core';
import { NgbActiveModal } from '@ng-bootstrap/ng-bootstrap';
import { Group } from '../models/group';
import { ErrorService } from '../error.service';
import { invoke, refreshOnIpc } from "../ipc";
import { MemoryService } from '../memory.service';
import { FormsModule } from '@angular/forms';
import { GroupNameExistsValidator } from './validators/group-name-exists.directive';

@Component({
    selector: 'app-edit-group-modal',
    templateUrl: './edit-group-modal.component.html',
    styleUrl: './edit-group-modal.component.css',
    changeDetection: ChangeDetectionStrategy.Eager,
    imports: [FormsModule, GroupNameExistsValidator]
})
export class EditGroupModalComponent {
  // Zoneless: re-render this view tree after Tauri calls settle (see ipc.ts).
  private readonly ipcRefresh = refreshOnIpc();
  activeModal = inject(NgbActiveModal);
  private error = inject(ErrorService);
  private memory = inject(MemoryService);

  editing: boolean = false;
  group: Group = {};
  loading = false;
  originalName?: string;

  save() {
    this.loading = true;
    if (this.editing)
      this.edit_group();
    else
      this.add_group();
    this.loading = false;
  }

  sanitize() {
    this.group.name = this.group.name?.trim();
    this.group.image = this.group.image?.trim();
  }

  async edit_group() {
    try {
      this.sanitize();
      await invoke("edit_custom_group", { group: this.group });
      this.error.success("Successfully updated category");
      this.memory.Refresh.next(true);
      this.activeModal.close("close");
    }
    catch (e) {
      this.error.handleError(e);
    }
  }

  async add_group() {
    try {
      this.sanitize();
      await invoke("add_custom_group", { group: this.group })
      this.error.success("Successfully added category");
      this.memory.RefreshSources.next(true);
      this.activeModal.close("close");
    }
    catch (e) {
      this.error.handleError(e);
    }
  }
}
