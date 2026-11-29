import { Injectable, signal } from "@angular/core";
import { Observable, Subject } from "rxjs";

export type ToastKind = "success" | "error" | "info";

export interface Toast {
  id: number;
  kind: ToastKind;
  message: string;
}

/** What a caller gets back; `onTap` fires once if the toast is clicked. */
export interface ToastRef {
  onTap: Observable<void>;
}

export const TOAST_DURATION_MS = 5000;

/**
 * Small in-house replacement for ngx-toastr: transient messages in the top
 * right corner, rendered by ToastContainerComponent.
 */
@Injectable({
  providedIn: "root",
})
export class ToastService {
  private nextId = 1;
  private taps = new Map<number, Subject<void>>();
  private timers = new Map<number, ReturnType<typeof setTimeout>>();
  private readonly list = signal<Toast[]>([]);
  readonly toasts = this.list.asReadonly();

  success(message: string): ToastRef {
    return this.show("success", message);
  }

  error(message: string): ToastRef {
    return this.show("error", message);
  }

  info(message: string): ToastRef {
    return this.show("info", message);
  }

  private show(kind: ToastKind, message: string): ToastRef {
    const id = this.nextId++;
    const tap = new Subject<void>();
    this.taps.set(id, tap);
    // Newest first, like the library this replaces.
    this.list.update((toasts) => [{ id, kind, message }, ...toasts]);
    this.timers.set(
      id,
      setTimeout(() => this.dismiss(id), TOAST_DURATION_MS),
    );
    return { onTap: tap.asObservable() };
  }

  /** Called by the container when a toast is clicked. */
  tap(id: number) {
    this.taps.get(id)?.next();
    this.dismiss(id);
  }

  dismiss(id: number) {
    clearTimeout(this.timers.get(id));
    this.timers.delete(id);
    this.taps.get(id)?.complete();
    this.taps.delete(id);
    this.list.update((toasts) => toasts.filter((toast) => toast.id !== id));
  }
}
