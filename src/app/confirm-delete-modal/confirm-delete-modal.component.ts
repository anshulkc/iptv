import { Component, ChangeDetectionStrategy, inject } from '@angular/core';
import { NgbActiveModal } from '@ng-bootstrap/ng-bootstrap';
import { ErrorService } from '../error.service';
import { invoke, refreshOnIpc } from "../ipc";

@Component({
    selector: 'app-confirm-delete-modal',
    templateUrl: './confirm-delete-modal.component.html',
    styleUrl: './confirm-delete-modal.component.css',
    changeDetection: ChangeDetectionStrategy.Eager
})
export class ConfirmDeleteModalComponent {
  // Zoneless: re-render this view tree after Tauri calls settle (see ipc.ts).
  private readonly ipcRefresh = refreshOnIpc();
  activeModal = inject(NgbActiveModal);
  private error = inject(ErrorService);

  loading: boolean = false;
  
  async delete() {
    this.loading = true;
    try {
      await invoke('delete_database');
    }
    catch (e) {
      this.error.handleError(e);
    }
    this.loading = false;
  }
}
