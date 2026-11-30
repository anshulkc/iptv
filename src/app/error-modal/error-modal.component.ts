import { Component, ChangeDetectionStrategy } from '@angular/core';
import { NgbActiveModal } from '@ng-bootstrap/ng-bootstrap';
import { writeText } from '@tauri-apps/plugin-clipboard-manager';
import { ToastService } from '../toast/toast.service';

@Component({
    selector: 'app-error-modal',
    templateUrl: './error-modal.component.html',
    styleUrl: './error-modal.component.css',
    changeDetection: ChangeDetectionStrategy.Eager,
    standalone: false
})
export class ErrorModalComponent {
  error?: string;
  constructor(public activeModal: NgbActiveModal, private toastr: ToastService) {
  }

  async copy() {
    await writeText(this.error!);
    this.toastr.success("Copied error");
  }
}
