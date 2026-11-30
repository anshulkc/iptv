import { Component, OnInit, ChangeDetectionStrategy, inject } from "@angular/core";
import { DownloadService } from "../download.service";
import { Download } from "../models/download";

@Component({
    selector: "app-download-manager",
    templateUrl: "./download-manager.component.html",
    styleUrl: "./download-manager.component.css",
    changeDetection: ChangeDetectionStrategy.Eager
})
export class DownloadManagerComponent implements OnInit {
  downloadService = inject(DownloadService);

  isMinimized: boolean = false;

  ngOnInit(): void {}

  getDownloads() {
    return Array.from(this.downloadService.Downloads.values());
  }

  toggleMinimize() {
    this.isMinimized = !this.isMinimized;
  }

  async cancelDownload(downloadId: string) {
    await this.downloadService.abortDownload(downloadId);
  }
}
