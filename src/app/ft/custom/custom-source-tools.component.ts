import { ChangeDetectionStrategy, Component, DestroyRef, ElementRef, effect, inject, input, untracked } from "@angular/core";
import { Source } from "../../models/source";
import { FocusService } from "../focus/focus.service";
import { CategoriesPanelComponent } from "./categories-panel.component";
import { ImportPanelComponent } from "./import-panel.component";
import { ChannelFormComponent } from "./channel-form.component";
import { CustomToolsService, ToolMode } from "./custom-tools.service";

/**
 * What a custom list's card in Settings adds to the card's own actions:
 * adding channels, and below them the form or step that was asked for.
 */
@Component({
  selector: "ft-custom-source-tools",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ChannelFormComponent, CategoriesPanelComponent, ImportPanelComponent],
  template: `
    <div class="ft-acts ft-acts-small">
      <button type="button" data-f [attr.data-k]="'tc' + id()" class="ft-act" [attr.aria-expanded]="tools.isOpen(id(), 'add-channel')" (click)="toggle('add-channel')">Add channel</button>
      <button type="button" data-f [attr.data-k]="'tg' + id()" class="ft-act" [attr.aria-expanded]="tools.isOpen(id(), 'categories')" (click)="toggle('categories')">Categories</button>
      <button type="button" data-f [attr.data-k]="'ti' + id()" class="ft-act" [attr.aria-expanded]="tools.isOpen(id(), 'import')" (click)="toggle('import')">Import channels</button>
    </div>
    @if (tools.isOpen(id(), "add-channel")) {
      <div class="ft-tools">
        <p class="ft-lbl ft-lbl-first">New channel</p>
        <ft-channel-form [sourceId]="id()" [k]="'tc' + id() + '-'" (saved)="done('add-channel')" (cancelled)="done('add-channel')" />
      </div>
    }
    @if (tools.isOpen(id(), "categories")) {
      <div class="ft-tools">
        <p class="ft-lbl ft-lbl-first">Categories</p>
        <ft-categories-panel [sourceId]="id()" (closed)="done('categories')" />
      </div>
    }
    @if (tools.isOpen(id(), "import")) {
      <div class="ft-tools">
        <p class="ft-lbl ft-lbl-first">Import channels</p>
        <ft-import-panel [sourceId]="id()" (closed)="done('import')" />
      </div>
    }
  `,
  styles: `
    .ft-lbl-first {
      margin-top: 0;
    }
    .ft-tools {
      margin: 0.5rem 0 0.4rem;
      border-left: 0.14rem solid var(--ft-accent);
      padding: 0.4rem 0 0.6rem 1.1rem;
    }
  `,
  host: { class: "block" },
})
export class CustomSourceToolsComponent {
  protected tools = inject(CustomToolsService);
  private focus = inject(FocusService);
  private host = inject<ElementRef<HTMLElement>>(ElementRef);

  readonly source = input.required<Source>();
  protected id() {
    return this.source().id!;
  }

  constructor() {
    const key = { "add-channel": "tc", categories: "tg", import: "ti" };
    let last: ToolMode | null = null;
    effect(() => {
      const open = this.tools.active();
      const mine = open?.sourceId === this.id() ? open.mode : null;
      untracked(() => {
        // Closed by Escape: focus must not fall to the page.
        if (last && !mine && !open) {
          const button = key[last] + this.id();
          requestAnimationFrame(() => {
            const active = document.activeElement;
            if (!active || active === document.body) this.focus.focus(this.focus.byKey(button, this.host.nativeElement));
          });
        }
        last = mine;
      });
    });
    inject(DestroyRef).onDestroy(() => {
      if (this.tools.active()?.sourceId === this.id()) this.tools.close();
    });
  }

  protected toggle(mode: ToolMode) {
    this.tools.toggle(this.id(), mode);
  }

  /** A tool finished or was cancelled: it closes and focus returns to its button. */
  protected done(mode: ToolMode) {
    this.tools.close();
    const key = { "add-channel": "tc", categories: "tg", import: "ti" }[mode] + this.id();
    requestAnimationFrame(() => this.focus.focus(this.focus.byKey(key, this.host.nativeElement)));
  }
}
