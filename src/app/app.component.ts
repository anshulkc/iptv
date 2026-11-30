import { refreshOnIpc } from "./ipc";
import { Component, HostListener, ChangeDetectionStrategy, inject } from "@angular/core";
import { DownloadService } from "./download.service";
import { RouterOutlet } from "@angular/router";
import { DownloadManagerComponent } from "./download-manager/download-manager.component";
import { ToastContainerComponent } from "./toast/toast-container.component";

@Component({
    selector: "app-root",
    templateUrl: "./app.component.html",
    styleUrl: "./app.component.css",
    changeDetection: ChangeDetectionStrategy.Eager,
    imports: [RouterOutlet, DownloadManagerComponent, ToastContainerComponent]
})
export class AppComponent {
  // Zoneless: re-render this view tree after Tauri calls settle (see ipc.ts).
  private readonly ipcRefresh = refreshOnIpc();
  private download = inject(DownloadService);

  title = "open-tv";

  @HostListener("document:contextmenu", ["$event"])
  onRightClick(event: MouseEvent) {
    const target = event.target as HTMLElement;
    if (this.isInsideMenuTrigger(target)) {
      return;
    }
    event.preventDefault();
  }

  private isInsideMenuTrigger(element: HTMLElement): boolean {
    return !!element.closest("[mat-menu-trigger-for], [matMenuTriggerFor]");
  }

  showDownloadManager() {
    return this.download.Downloads.size > 0;
  }
}
