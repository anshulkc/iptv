import { Component, ChangeDetectionStrategy, inject } from "@angular/core";
import { ToastService } from "./toast.service";

@Component({
    selector: "app-toasts",
    template: `
    <div class="app-toast-container" aria-live="polite">
      @for (toast of toasts.toasts(); track trackToast($index, toast)) {
        <div
          class="app-toast app-toast-{{ toast.kind }}"
          [attr.role]="toast.kind == 'error' ? 'alert' : 'status'"
          (click)="toasts.tap(toast.id)"
          >
          {{ toast.message }}
        </div>
      }
    </div>
    `,
    changeDetection: ChangeDetectionStrategy.Eager
})
export class ToastContainerComponent {
  toasts = inject(ToastService);


  trackToast(_index: number, toast: { id: number }) {
    return toast.id;
  }
}
