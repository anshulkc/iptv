import { Component } from "@angular/core";
import { ToastService } from "./toast.service";

@Component({
    selector: "app-toasts",
    template: `
    <div class="app-toast-container" aria-live="polite">
      <div
        *ngFor="let toast of toasts.toasts(); trackBy: trackToast"
        class="app-toast app-toast-{{ toast.kind }}"
        [attr.role]="toast.kind == 'error' ? 'alert' : 'status'"
        (click)="toasts.tap(toast.id)"
      >
        {{ toast.message }}
      </div>
    </div>
  `,
    standalone: false
})
export class ToastContainerComponent {
  constructor(public toasts: ToastService) {}

  trackToast(_index: number, toast: { id: number }) {
    return toast.id;
  }
}
