import { ChangeDetectionStrategy, Component, input } from "@angular/core";
import { Item } from "../models";
import { CustomPanel } from "./custom-panel";
import { DeleteChannelPanelComponent, EditChannelPanelComponent } from "./channel-panels.component";
import { RestreamPanelComponent } from "./restream-panel.component";

/** Picks the panel of this folder that an expanded line asked for. */
@Component({
  selector: "ft-custom-panel",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [RestreamPanelComponent, EditChannelPanelComponent, DeleteChannelPanelComponent],
  template: `
    @switch (panel()) {
      @case ("restream") {
        <ft-restream-panel [opened]="opened()" [lineKey]="lineKey()" />
      }
      @case ("edit-channel") {
        <ft-edit-channel-panel [opened]="opened()" [lineKey]="lineKey()" />
      }
      @case ("delete-channel") {
        <ft-delete-channel-panel [opened]="opened()" [lineKey]="lineKey()" />
      }
    }
  `,
  host: { class: "block" },
})
export class CustomPanelComponent {
  readonly panel = input.required<CustomPanel>();
  readonly opened = input.required<Item>();
  readonly lineKey = input.required<string>();
}
