import { ChangeDetectionStrategy, Component, computed, input, output } from "@angular/core";

/**
 * Presentational blocks that depend on nothing else in ui/: a group with its
 * hanging label, placeholder lines, a notice. (Kept apart from blocks.ts so
 * that the details panel, which a line contains, can use them.)
 */

/** A group of lines with its label hanging in the left margin. */
@Component({
  selector: "ft-group",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (label()) {
      <div class="ft-gl">
        {{ label() }}
        @if (sub()) {
          <small>{{ sub() }}</small>
        }
      </div>
    }
    <ng-content />
  `,
  host: { class: "ft-grp" },
})
export class GroupComponent {
  readonly label = input("");
  /** A quiet second line under the label: "4 found", "Sunday evening". */
  readonly sub = input("");
}

/** Placeholder lines while a list loads. */
@Component({
  selector: "ft-lines-skeleton",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @for (_ of slots(); track $index) {
      <div class="ft-ln ft-ln-skeleton"><span class="ft-th ft-th-ident"></span><span class="ft-tx"><span class="ft-skeleton-text"></span><span class="ft-skeleton-text ft-skeleton-short"></span></span></div>
    }
  `,
  host: { class: "block", "aria-hidden": "true" },
})
export class LinesSkeletonComponent {
  readonly count = input(3);
  protected readonly slots = computed(() => Array.from({ length: this.count() }));
}

/** Something failed: a quiet sentence, a way to try again and optionally the details. */
@Component({
  selector: "ft-notice",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <span>{{ message() }}</span>
    @if (retryLabel()) {
      <button type="button" data-f [attr.data-k]="k()" class="ft-act" (click)="retry.emit()">{{ retryLabel() }}</button>
    }
    @if (detailsLabel()) {
      <button type="button" data-f [attr.data-k]="k() + 'details'" class="ft-act" (click)="details.emit()">{{ detailsLabel() }}</button>
    }
  `,
  host: { class: "ft-notice", role: "alert" },
})
export class NoticeComponent {
  readonly message = input.required<string>();
  readonly retryLabel = input("Try again");
  readonly detailsLabel = input("");
  readonly k = input("retry");
  readonly retry = output<void>();
  readonly details = output<void>();
}
