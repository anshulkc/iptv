import { refreshOnIpc } from "../../ipc";
import { Component, ChangeDetectionStrategy, inject } from '@angular/core';
import { NgbActiveModal } from '@ng-bootstrap/ng-bootstrap';

@Component({
    selector: 'app-confirm-modal',
    templateUrl: './confirm-modal.component.html',
    styleUrl: './confirm-modal.component.css',
    changeDetection: ChangeDetectionStrategy.Eager
})
export class ConfirmModalComponent {
  // Zoneless: re-render this view tree after Tauri calls settle (see ipc.ts).
  private readonly ipcRefresh = refreshOnIpc();
  activeModal = inject(NgbActiveModal);
}
