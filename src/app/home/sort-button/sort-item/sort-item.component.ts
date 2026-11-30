import { Component, ChangeDetectionStrategy, inject, input } from "@angular/core";
import { SortType, getSortTypeText } from "../../../models/sortType";
import { MemoryService } from "../../../memory.service";
import { MatMenuItem } from "@angular/material/menu";

@Component({
    selector: "app-sort-item",
    templateUrl: "./sort-item.component.html",
    styleUrl: "./sort-item.component.css",
    changeDetection: ChangeDetectionStrategy.Eager,
    imports: [MatMenuItem]
})
export class SortItemComponent {
  memory = inject(MemoryService);


  readonly sortType = input<SortType>();

  getText(): String {
    return getSortTypeText(this.sortType());
  }

  notifySortChange() {
    this.memory.Sort.next([this.sortType()!, true]);
  }
}
