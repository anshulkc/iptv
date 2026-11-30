import { Component, ChangeDetectionStrategy, inject } from '@angular/core';
import { NgbActiveModal } from '@ng-bootstrap/ng-bootstrap';
import { ErrorService } from '../error.service';
import { invoke } from '@tauri-apps/api/core';

@Component({
    selector: 'app-confirm-delete-modal',
    templateUrl: './confirm-delete-modal.component.html',
    styleUrl: './confirm-delete-modal.component.css',
    changeDetection: ChangeDetectionStrategy.Eager
})
export class ConfirmDeleteModalComponent {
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
