import { Component, EventEmitter, Input, Output, ChangeDetectionStrategy } from "@angular/core";
import { Shortcut } from "./shortcuts";

/** The F1 overlay listing every shortcut of the current screen. */
@Component({
    selector: "app-shortcut-help",
    template: `
    <div class="shortcut-help-backdrop" (click)="close.emit()">
      <div class="shortcut-help" role="dialog" aria-modal="true" aria-label="Keyboard shortcuts" (click)="$event.stopPropagation()">
        <h4 class="mb-3">Help</h4>
        @for (shortcut of shortcuts; track shortcut) {
          <div class="shortcut-help-row">
            <div class="shortcut-help-text">
              <div class="shortcut-help-label">{{ shortcut.label }}</div>
              <div>{{ shortcut.description }}</div>
            </div>
            <div class="shortcut-help-keys">
              @for (key of keysOf(shortcut); track key) {
                <kbd>{{ key }}</kbd>
              }
            </div>
          </div>
        }
      </div>
    </div>
    `,
    changeDetection: ChangeDetectionStrategy.Eager,
    standalone: false
})
export class ShortcutHelpComponent {
  @Input() shortcuts: Shortcut[] = [];
  @Output() close = new EventEmitter<void>();

  keysOf(shortcut: Shortcut): string[] {
    return Array.isArray(shortcut.key) ? shortcut.key : [shortcut.key];
  }
}
