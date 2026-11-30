import { ChangeDetectionStrategy, Component, ElementRef, computed, effect, inject, signal, untracked, viewChild } from "@angular/core";
import { FocusService } from "../focus/focus.service";
import { displayName } from "../models";
import { ActionMenuService } from "./action-menu.service";
import { ItemAction, ItemActionsService } from "./item-actions.service";

/**
 * The action menu of one item. One instance lives in the shell; items ask
 * for it through ActionMenuService (right-click, the Menu key, Shift+F10 or
 * holding Enter).
 */
@Component({
  selector: "ft-action-menu",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (menu.state(); as open) {
      <div class="ft-menu-scrim" (click)="menu.close()" (contextmenu)="$event.preventDefault(); menu.close()"></div>
      <div
        #panel
        data-zone="menu"
        role="menu"
        class="ft-menu"
        [attr.aria-label]="'Actions for ' + name()"
        [style.left.px]="position().x"
        [style.top.px]="position().y"
      >
        <div class="ft-menu-title">{{ name() }}</div>
        @for (action of actions(); track action.id) {
          <button type="button" role="menuitem" data-f [attr.data-k]="'act-' + action.id" class="ft-menu-item" [class.ft-menu-item-warn]="action.warn" (click)="run(action)">
            {{ action.label }}
          </button>
        }
      </div>
    }
  `,
})
export class ActionMenuComponent {
  protected menu = inject(ActionMenuService);
  private itemActions = inject(ItemActionsService);
  private focus = inject(FocusService);

  private readonly panel = viewChild<ElementRef<HTMLElement>>("panel");
  protected readonly name = computed(() => {
    const open = this.menu.state();
    return open ? displayName(open.item) : "";
  });
  protected readonly actions = computed<ItemAction[]>(() => {
    const open = this.menu.state();
    return open ? this.itemActions.actionsFor(open.item, open.openerKey, open.context) : [];
  });
  /** Where the panel sits: the requested point, moved to stay inside the window. */
  protected readonly position = signal({ x: 0, y: 0 });

  constructor() {
    let previousScope: HTMLElement | null = null;
    let openerKey: string | null = null;
    let wasOpen = false;
    effect(() => {
      const open = this.menu.state();
      const panel = this.panel()?.nativeElement ?? null;
      untracked(() => {
        if (open && panel) {
          if (!wasOpen) previousScope = this.focus.scope();
          wasOpen = true;
          openerKey = open.openerKey;
          const rect = panel.getBoundingClientRect();
          this.position.set({
            x: Math.max(8, Math.min(open.x, window.innerWidth - rect.width - 8)),
            y: Math.max(8, Math.min(open.y, window.innerHeight - rect.height - 8)),
          });
          this.focus.scope.set(panel);
          requestAnimationFrame(() => this.focus.focus(this.focus.focusables(panel)[0]));
        } else if (!open && wasOpen) {
          wasOpen = false;
          this.focus.scope.set(previousScope);
          const key = openerKey;
          requestAnimationFrame(() => {
            // An action may have moved focus on purpose (a sheet that opened).
            const active = document.activeElement as HTMLElement | null;
            if (!active || active === document.body || !active.isConnected) this.focus.focus(this.focus.byKey(key));
          });
        }
      });
    });
  }

  protected run(action: ItemAction) {
    this.menu.close();
    action.run();
  }
}
