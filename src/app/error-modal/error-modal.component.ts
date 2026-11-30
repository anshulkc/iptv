import { Component, ChangeDetectionStrategy, inject } from '@angular/core';
import { NgbActiveModal } from '@ng-bootstrap/ng-bootstrap';
import { writeText, refreshOnIpc } from "../ipc";
import { ToastService } from '../toast/toast.service';

@Component({
    selector: 'app-error-modal',
    templateUrl: './error-modal.component.html',
    styleUrl: './error-modal.component.css',
    changeDetection: ChangeDetectionStrategy.Eager
})
export class ErrorModalComponent {
  // Zoneless: re-render this view tree after Tauri calls settle (see ipc.ts).
  private readonly ipcRefresh = refreshOnIpc();
  activeModal = inject(NgbActiveModal);
  private toastr = inject(ToastService);

  error?: string;

  async copy() {
    await writeText(this.error!);
    this.toastr.success("Copied error");
  }
}
