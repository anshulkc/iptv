import { Component, ChangeDetectionStrategy, inject } from '@angular/core';
import { NgbActiveModal } from '@ng-bootstrap/ng-bootstrap';
import { writeText } from '@tauri-apps/plugin-clipboard-manager';
import { ToastService } from '../toast/toast.service';

@Component({
    selector: 'app-error-modal',
    templateUrl: './error-modal.component.html',
    styleUrl: './error-modal.component.css',
    changeDetection: ChangeDetectionStrategy.Eager
})
export class ErrorModalComponent {
  activeModal = inject(NgbActiveModal);
  private toastr = inject(ToastService);

  error?: string;

  async copy() {
    await writeText(this.error!);
    this.toastr.success("Copied error");
  }
}
