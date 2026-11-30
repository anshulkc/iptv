import { ChangeDetectionStrategy, Component, computed, effect, inject, signal, untracked } from "@angular/core";
import { Router } from "@angular/router";
import { HlmButtonImports } from "@spartan-ng/helm/button";
import { HlmInputImports } from "@spartan-ng/helm/input";
import { HlmLabelImports } from "@spartan-ng/helm/label";
import { HlmSwitchImports } from "@spartan-ng/helm/switch";
import { ErrorService } from "../../error.service";
import { LatestGuard } from "../../home/search-pipeline";
import { open } from "../../ipc";
import { MemoryService } from "../../memory.service";
import { Source } from "../../models/source";
import { SourceType } from "../../models/sourceType";
import { ToastService } from "../../toast/toast.service";
import { CatalogService } from "../data/catalog.service";
import { FocusService } from "../focus/focus.service";
import { Direction } from "../focus/spatial";
import { useFtLook } from "../ft-look";
import { normalizeXtreamUrl } from "./xtream-url";

type Kind = "xtream" | "link" | "file" | "custom" | "import";

interface KindInfo {
  kind: Kind;
  title: string;
  text: string;
  action: string;
}

const MAIN_KINDS: KindInfo[] = [
  {
    kind: "xtream",
    title: "Xtream login",
    text: "A server address, a username and a password. Gives live TV, films, series and the programme guide.",
    action: "Log in",
  },
  {
    kind: "link",
    title: "Playlist link",
    text: "One M3U address from your provider. Can be refreshed when the provider adds channels.",
    action: "Fetch playlist",
  },
  {
    kind: "file",
    title: "Playlist file",
    text: "An .m3u or .m3u8 file on this device. It cannot refresh itself.",
    action: "Choose file…",
  },
];

const OTHER_KINDS: KindInfo[] = [
  { kind: "custom", title: "Empty custom list", text: "A list you fill with your own channels.", action: "Create list" },
  { kind: "import", title: "Import a Fred TV export", text: "An .otvp file exported from Fred TV.", action: "Choose export file…" },
];

const ARROWS: Record<string, Direction> = { ArrowUp: "up", ArrowDown: "down", ArrowLeft: "left", ArrowRight: "right" };

/** Adding a source: choose how you get your TV, fill in the details, import. */
@Component({
  selector: "ft-setup-view",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [HlmButtonImports, HlmInputImports, HlmLabelImports, HlmSwitchImports],
  templateUrl: "./setup-view.component.html",
  host: {
    class: "block h-dvh overflow-auto",
    "(document:keydown)": "onKeyDown($event)",
    "(document:mousedown)": "onMouseDown()",
  },
})
export class SetupViewComponent {
  private router = inject(Router);
  private catalog = inject(CatalogService);
  private error = inject(ErrorService);
  private toast = inject(ToastService);
  private focus = inject(FocusService);
  private memory = inject(MemoryService);
  private nameGuard = new LatestGuard();

  protected readonly mainKinds = MAIN_KINDS;
  protected readonly otherKinds = OTHER_KINDS;
  /** True when reached from Settings to add one more source. */
  protected readonly additional = this.memory.AddingAdditionalSource;

  protected readonly kind = signal<Kind | null>(null);
  protected readonly info = computed(() => [...MAIN_KINDS, ...OTHER_KINDS].find((k) => k.kind === this.kind()) ?? null);
  protected readonly importing = signal(false);

  protected readonly name = signal("");
  protected readonly url = signal("");
  protected readonly username = signal("");
  protected readonly password = signal("");
  protected readonly userAgent = signal("");
  protected readonly useTvgId = signal(false);
  protected readonly showPassword = signal(false);
  protected readonly showAdvanced = signal(false);
  /** Set once Submit was pressed, so empty required fields are only flagged then. */
  protected readonly submitted = signal(false);
  protected readonly nameTaken = signal(false);
  protected readonly failure = signal<string | null>(null);

  protected readonly needsName = computed(() => this.kind() !== "import");
  protected readonly needsUrl = computed(() => this.kind() === "xtream" || this.kind() === "link");
  protected readonly needsLogin = computed(() => this.kind() === "xtream");
  protected readonly hasAdvanced = computed(() => ["xtream", "link", "file"].includes(this.kind() ?? ""));

  protected readonly errors = computed(() => {
    const errors: Partial<Record<"name" | "url" | "username" | "password", string>> = {};
    if (this.needsName() && !this.name().trim()) errors.name = "Give this source a name.";
    else if (this.nameTaken()) errors.name = "This source name is already taken.";
    if (this.needsUrl()) {
      const url = this.url().trim();
      if (!url) errors.url = "Enter the address your provider gave you.";
      else if (this.kind() === "xtream") {
        try {
          normalizeXtreamUrl(url);
        } catch {
          errors.url = "This is not a valid address.";
        }
      } else if (!/^https?:\/\/\S+$/i.test(url)) errors.url = "The address must start with http:// or https://.";
    }
    if (this.needsLogin()) {
      if (!this.username().trim()) errors.username = "Enter your username.";
      if (!this.password().trim()) errors.password = "Enter your password.";
    }
    return errors;
  });
  /** Errors as shown: "taken" at once, missing fields after the first submit. */
  protected readonly shown = computed(() => {
    const errors = this.errors();
    if (this.submitted()) return errors;
    return this.nameTaken() ? { name: errors.name } : {};
  });
  protected readonly valid = computed(() => Object.keys(this.errors()).length === 0);

  constructor() {
    useFtLook();
    // Check the name against existing sources shortly after typing stops.
    effect((onCleanup) => {
      const name = this.name().trim();
      const token = this.nameGuard.next();
      this.nameTaken.set(false);
      if (!name) return;
      const timer = setTimeout(async () => {
        try {
          const taken = await this.catalog.sourceNameExists(name);
          if (this.nameGuard.isCurrent(token)) this.nameTaken.set(taken);
        } catch (e) {
          console.error(e);
        }
      }, 300);
      onCleanup(() => clearTimeout(timer));
    });
    // Land on the first control of whichever step is showing.
    effect(() => {
      this.kind();
      this.importing();
      untracked(() =>
        requestAnimationFrame(() => {
          const all = this.focus.focusables(document.querySelector("ft-setup-view") ?? document);
          // On the form, start in the first field rather than on Back.
          const first = all.find((el) => el.matches("input")) ?? all[0];
          if (first && document.activeElement === document.body) first.focus({ preventScroll: true });
        }),
      );
    });
  }

  protected choose(kind: Kind) {
    this.kind.set(kind);
    this.submitted.set(false);
    this.failure.set(null);
  }

  protected back() {
    if (this.importing()) return;
    if (this.kind()) {
      this.kind.set(null);
      this.failure.set(null);
    } else if (this.additional()) {
      this.router.navigateByUrl("/settings");
    }
  }

  protected async submit() {
    this.submitted.set(true);
    this.failure.set(null);
    if (!this.valid() || this.importing()) return;
    const kind = this.kind()!;
    const name = this.name().trim();
    try {
      if (kind === "import") {
        const file = await open({
          multiple: false,
          directory: false,
          title: "Select Fred TV export file (.otvp)",
          filters: [{ name: "extension", extensions: ["otvp"] }],
        });
        if (!file) return;
        this.importing.set(true);
        await this.catalog.importSource(file, name || undefined);
      } else {
        const source: Source = { name, enabled: true };
        if (kind === "file") {
          const file = await open({
            multiple: false,
            directory: false,
            filters: [{ name: "extension", extensions: ["m3u", "m3u8"] }],
          });
          if (!file) return;
          source.source_type = SourceType.M3U;
          source.url = file;
          source.use_tvg_id = this.useTvgId();
        } else if (kind === "link") {
          source.source_type = SourceType.M3ULink;
          source.url = this.url().trim();
          source.use_tvg_id = this.useTvgId();
        } else if (kind === "xtream") {
          const normalized = normalizeXtreamUrl(this.url());
          if (normalized.assumedHttp) this.toast.info("The address had no http:// or https://, so http was used");
          source.source_type = SourceType.Xtream;
          source.url = normalized.url;
          source.username = this.username().trim();
          source.password = this.password().trim();
        } else {
          source.source_type = SourceType.Custom;
        }
        const agent = this.userAgent().trim();
        if (agent && kind !== "custom" && kind !== "file") source.user_agent = agent;
        this.importing.set(true);
        await this.catalog.addSource(source);
      }
      this.toast.success(`"${name || "Source"}" added`);
      this.memory.AddingAdditionalSource.set(false);
      this.router.navigateByUrl("/");
    } catch (e) {
      console.error(e);
      this.failure.set(
        kind === "xtream"
          ? "Could not log in. Check the address, username and password."
          : kind === "link"
            ? "Could not fetch the playlist. Check the address."
            : kind === "file"
              ? "Could not read that playlist file."
              : kind === "import"
                ? "Could not import that file."
                : "Could not create the list.",
      );
      this.failureDetail = e;
    }
    this.importing.set(false);
  }

  private failureDetail: unknown;

  protected showFailureDetails() {
    this.error.showDetails(this.failureDetail);
  }

  // ---- keyboard: this page is outside the shell, so it handles its own keys ----

  protected onMouseDown() {
    delete document.body.dataset["kbd"];
  }

  protected onKeyDown(event: KeyboardEvent) {
    if (event.metaKey || event.ctrlKey || event.altKey) return;
    document.body.dataset["kbd"] = "1";
    const target = event.target as HTMLElement | null;
    const inField = !!target?.matches?.("input, textarea");
    if (event.key === "Escape" || event.key === "BrowserBack" || (event.key === "Backspace" && !inField)) {
      event.preventDefault();
      this.back();
      return;
    }
    const direction = ARROWS[event.key];
    if (!direction) return;
    // Left and right belong to the text cursor inside a field.
    if (inField && (direction === "left" || direction === "right")) return;
    event.preventDefault();
    this.focus.move(direction);
  }
}
