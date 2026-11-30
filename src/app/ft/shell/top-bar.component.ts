import { ChangeDetectionStrategy, Component, ElementRef, input, output, viewChild } from "@angular/core";
import { TabId } from "../models";

export interface TopBarTab {
  id: TabId;
  label: string;
  /** Result count shown beside the label while searching, else null. */
  count: string | null;
}

/**
 * The bar at the top of the shell: search field with recent searches, the
 * section tabs and the settings button. Presentation only; the shell decides
 * what the tabs do and owns the keyboard.
 */
@Component({
  selector: "ft-top-bar",
  changeDetection: ChangeDetectionStrategy.OnPush,
  templateUrl: "./top-bar.component.html",
  host: { class: "contents" },
})
export class TopBarComponent {
  readonly query = input.required<string>();
  readonly searching = input.required<boolean>();
  readonly tabs = input.required<TopBarTab[]>();
  readonly currentTab = input.required<TabId>();
  readonly recents = input.required<string[]>();
  readonly showRecents = input.required<boolean>();
  /** The bar is behind a sheet and must not take focus. */
  readonly blocked = input(false);

  readonly queryChange = output<string>();
  readonly clear = output<void>();
  readonly tabChosen = output<TabId>();
  readonly recentChosen = output<string>();
  readonly recentRemoved = output<string>();
  readonly settings = output<void>();

  private readonly box = viewChild.required<ElementRef<HTMLInputElement>>("q");
  private readonly wrap = viewChild.required<ElementRef<HTMLElement>>("searchWrap");

  /** The search field, for the shell's key handling. */
  get searchBox(): HTMLInputElement {
    return this.box().nativeElement;
  }

  /** Whether an element is the search field or its recent-searches list. */
  ownsSearchFocus(element: Element | null): boolean {
    return !!element && this.wrap().nativeElement.contains(element);
  }
}
