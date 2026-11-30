import { Component, HostListener, ChangeDetectionStrategy, inject } from "@angular/core";
import { Router } from "@angular/router";
import { NgbModal, NgbTooltip } from "@ng-bootstrap/ng-bootstrap";
import { ToastService } from "../toast/toast.service";
import { invoke } from "@tauri-apps/api/core";
import { SourceType } from "../models/sourceType";
import { Source } from "../models/source";
import { open } from "@tauri-apps/plugin-dialog";
import { ConfirmModalComponent } from "./confirm-modal/confirm-modal.component";
import { MemoryService } from "../memory.service";
import { ErrorService } from "../error.service";
import { ConfirmDeleteModalComponent } from "../confirm-delete-modal/confirm-delete-modal.component";
import { NgClass } from "@angular/common";
import { FormsModule } from "@angular/forms";
import { SourceNameExistsValidator } from "./validators/source-name-exists-validator.directive";
import { NotEmptyValidatorDirective } from "./validators/not-empty-validator.directive";
import { LoadingComponent } from "../loading/loading.component";

@Component({
    selector: "app-setup",
    templateUrl: "./setup.component.html",
    styleUrl: "./setup.component.css",
    changeDetection: ChangeDetectionStrategy.Eager,
    imports: [NgbTooltip, NgClass, FormsModule, SourceNameExistsValidator, NotEmptyValidatorDirective, LoadingComponent]
})
export class SetupComponent {
  private nav = inject(Router);
  private toastr = inject(ToastService);
  private modalService = inject(NgbModal);
  memory = inject(MemoryService);
  private error = inject(ErrorService);
  private modal = inject(NgbModal);

  loading = false;
  sourceTypeEnum = SourceType;
  source: Source = {
    source_type: SourceType.M3U,
    enabled: true,
    use_tvg_id: false,
  };

  @HostListener("document:keydown", ["$event"])
  onKeyDown(event: KeyboardEvent) {
    if (
      (event.key == "Escape" || event.key == "Backspace") &&
      this.memory.AddingAdditionalSource &&
      !this.isInputFocused()
    ) {
      this.goBack();
      event.preventDefault();
    }
  }

  isInputFocused(): boolean {
    const activeElement = document.activeElement;
    return (
      activeElement instanceof HTMLInputElement ||
      activeElement instanceof HTMLTextAreaElement ||
      activeElement instanceof HTMLSelectElement
    );
  }

  ngOnInit(): void { }

  switchMode(sourceType: SourceType) {
    this.source.source_type = sourceType;
  }

  goBack() {
    this.nav.navigateByUrl("settings");
  }

  async getM3U() {
    this.removeUnusedFieldsFromSource();
    const file = await open({
      multiple: false,
      directory: false,
      filters: [{ name: "extension", extensions: ["m3u", "m3u8"] }],
    });
    if (file == null) {
      return;
    }
    this.loading = true;
    this.source.url = file;
    try {
      await invoke("get_m3u8", { source: this.source });
      this.success();
    } catch (e) {
      this.error.handleError(e, "Could not parse selected file");
    }
    this.loading = false;
  }

  success() {
    this.toastr.success(`"${this.source.name}" successfully added`);
    this.nav.navigateByUrl("");
  }

  removeUnusedFieldsFromSource() {
    this.source.username = undefined;
    this.source.password = undefined;
  }

  async submit() {
    this.source.name = this.source.name?.trim();
    switch (this.source.source_type) {
      case SourceType.M3U:
        await this.getM3U();
        break;
      case SourceType.M3ULink:
        await this.getM3ULink();
        break;
      case SourceType.Xtream:
        await this.getXtream();
        break;
      case SourceType.Custom:
        await this.custom();
        break;
      case SourceType.CustomImport:
        await this.customImport();
        break;
    }
  }

  async customImport() {
    const file = await open({
      multiple: false,
      directory: false,
      canCreateDirectories: false,
      title: "Select Fred TV export file (.otvp)",
      filters: [{ name: "extension", extensions: ["otvp"] }],
    });
    if (file == null) {
      return;
    }
    let nameOverride = this.source.name?.trim();
    if (nameOverride == "") nameOverride = undefined;
    try {
      await invoke("import", { path: file, nameOverride: nameOverride });
      this.success();
    } catch (e) {
      this.error.handleError(e, "Invalid URL or credentials. Please try again");
    }
  }

  async custom() {
    this.loading = true;
    try {
      await invoke("add_custom_source", { name: this.source.name });
      this.success();
    } catch (e) {
      this.error.handleError(e, "Invalid URL or credentials. Please try again");
    }
    this.loading = false;
  }

  async getM3ULink() {
    this.removeUnusedFieldsFromSource();
    this.source.url = this.source.url?.trim();
    this.loading = true;
    try {
      await invoke("get_m3u8_from_link", { source: this.source });
      this.success();
    } catch (e) {
      this.error.handleError(e, "Invalid URL or credentials. Please try again");
    }
    this.loading = false;
  }

  async getXtream() {
    this.loading = true;
    this.source.use_tvg_id = undefined;
    this.source.url = this.source.url?.trim();
    this.source.username = this.source.username?.trim();
    this.source.password = this.source.password?.trim();
    if (!this.source?.url?.startsWith("http://") && !this.source?.url?.startsWith("https://")) {
      this.source.url = `http://${this.source.url}`;
      this.toastr.info("Since the given URL lacked a protocol, http was assumed");
    }
    try {
      // Inside the try: a URL that cannot be parsed must not leave the form
      // stuck on the loading screen.
      let url = new URL(this.source.url);
      if (url.pathname == "/") {
        let result = await this.modalService.open(ConfirmModalComponent, {
          keyboard: false,
          backdrop: "static",
        }).result;
        if (result == "correct") {
          url.pathname = "/player_api.php";
          this.source.url = url.toString();
        }
      }
      await invoke("get_xtream", { source: this.source });
      this.success();
    } catch (e) {
      this.error.handleError(e, "Invalid URL or credentials. Please try again");
    }
    this.loading = false;
  }

  async nuke() {
    const modalRef = this.modal.open(ConfirmDeleteModalComponent, {
      backdrop: "static",
      size: "xl",
    });
    modalRef.componentInstance.name = "ConfirmDeleteModal";
  }
}
