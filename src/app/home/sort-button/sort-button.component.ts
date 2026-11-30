import { Component, Input, ViewChild, ChangeDetectionStrategy, inject } from "@angular/core";
import { MemoryService } from "../../memory.service";
import { MatMenuTrigger, MatMenu, MatMenuContent } from "@angular/material/menu";
import { SORT_TYPES, SortType } from "../../models/sortType";
import { SortItemComponent } from "./sort-item/sort-item.component";

@Component({
    selector: "app-sort-button",
    templateUrl: "./sort-button.component.html",
    styleUrl: "./sort-button.component.css",
    changeDetection: ChangeDetectionStrategy.Eager,
    imports: [MatMenuTrigger, MatMenu, MatMenuContent, SortItemComponent]
})
export class SortButtonComponent {
  private memory = inject(MemoryService);

  menuTopLeftPosition = { x: 0, y: 0 };
  sortTypes = SORT_TYPES;
  @ViewChild(MatMenuTrigger, { static: true }) matMenuTrigger!: MatMenuTrigger;

  click(event: MouseEvent) {
    event.preventDefault();
    // A click made with the keyboard carries no pointer position.
    const fromKeyboard = event.detail === 0;
    const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
    this.menuTopLeftPosition.x = fromKeyboard ? rect.left : event.clientX;
    this.menuTopLeftPosition.y = fromKeyboard ? rect.bottom : event.clientY;
    if (this.memory.currentContextMenu?.menuOpen) this.memory.currentContextMenu.closeMenu();
    this.memory.currentContextMenu = this.matMenuTrigger;
    this.matMenuTrigger.openMenu();
  }
}
