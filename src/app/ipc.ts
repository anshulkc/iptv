/**
 * The app's doorway to Tauri. Every call that leaves the webview (commands,
 * events, native dialogs) goes through here.
 *
 * The app runs without zone.js, so nothing re-renders automatically when a
 * promise settles. New code should keep view state in signals. The older
 * screens still keep it in plain fields that they change after awaiting a
 * command; for them, each wrapper below asks Angular for one refresh once the
 * call has settled and the code awaiting it has run.
 */
import { ChangeDetectorRef, DestroyRef, inject } from "@angular/core";
import { invoke as tauriInvoke, InvokeArgs } from "@tauri-apps/api/core";
import { getVersion as tauriGetVersion } from "@tauri-apps/api/app";
import { listen as tauriListen, EventCallback, UnlistenFn } from "@tauri-apps/api/event";
import { writeText as tauriWriteText } from "@tauri-apps/plugin-clipboard-manager";
import { open as tauriOpen, save as tauriSave } from "@tauri-apps/plugin-dialog";

export type { UnlistenFn } from "@tauri-apps/api/event";

const views = new Set<ChangeDetectorRef>();
let pending = false;

/**
 * Registers a view to be re-rendered after Tauri calls settle and returns a
 * function that removes it again. Use refreshOnIpc() from a component.
 */
export function registerView(view: Pick<ChangeDetectorRef, "markForCheck">): () => void {
  views.add(view as ChangeDetectorRef);
  return () => views.delete(view as ChangeDetectorRef);
}

/**
 * Call in a field initializer of a component that is the root of its own view
 * tree: the app root, and every component opened as a dialog (dialogs are
 * attached next to the app root, not inside it). Children are covered by
 * their root.
 */
export function refreshOnIpc(): void {
  const unregister = registerView(inject(ChangeDetectorRef));
  inject(DestroyRef).onDestroy(unregister);
}

/**
 * Asks for one refresh in a later task. A task, not a microtask: the code
 * awaiting the call resumes in microtasks and must have changed its state
 * before the views are marked. Several requests in one turn become one.
 */
export function requestViewRefresh() {
  if (pending) return;
  pending = true;
  setTimeout(() => {
    pending = false;
    for (const view of views) view.markForCheck();
  });
}

function settled<T>(promise: Promise<T>): Promise<T> {
  promise.then(requestViewRefresh, requestViewRefresh);
  return promise;
}

export function invoke<T>(cmd: string, args?: InvokeArgs): Promise<T> {
  return settled(tauriInvoke<T>(cmd, args));
}

export function listen<T>(event: string, handler: EventCallback<T>): Promise<UnlistenFn> {
  return settled(
    tauriListen<T>(event, (payload) => {
      try {
        handler(payload);
      } finally {
        requestViewRefresh();
      }
    }),
  );
}

export const open: typeof tauriOpen = ((options?: any) => settled(tauriOpen(options))) as typeof tauriOpen;

export const save: typeof tauriSave = ((options?: any) => settled(tauriSave(options))) as typeof tauriSave;

export function getVersion(): Promise<string> {
  return settled(tauriGetVersion());
}

export function writeText(text: string): Promise<void> {
  return settled(tauriWriteText(text));
}
