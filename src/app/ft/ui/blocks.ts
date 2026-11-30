import { ChangeDetectionStrategy, Component, computed, input, output } from "@angular/core";
import { Channel } from "../../models/channel";
import { ChannelRowComponent, PosterComponent, TileComponent } from "./items";
import { kindOf } from "../models";

/**
 * The presentational building blocks of the new screens. Feature components
 * (search, home, browse) say WHAT to show with these; how it looks lives
 * here, in ui/items.ts and in the tokens and classes of tailwind.css, so a
 * restyle or a different shape for a block is a change in one place.
 */

/** How a set of items is laid out. */
export type CollectionLayout =
  /** Compact tiles in a wrapping grid. */
  | "tiles"
  /** Channel rows with a favourite star. */
  | "rows"
  /** Poster cards in a wrapping grid. */
  | "posters"
  /** Poster cards, first line only. */
  | "poster-line";

export interface CollectionItem {
  channel: Channel;
  /** A line of context under the name. */
  sub?: string;
  /** Progress, 1 to 100. */
  percent?: number | null;
}

/** A heading with an optional count and action, over its content. */
@Component({
  selector: "ft-section",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (heading() || (count() !== null && count() !== "")) {
      <div class="ft-hd">
        @if (level() === 1) {
          <h1>{{ heading() }}</h1>
        } @else {
          <h2>{{ heading() }}</h2>
        }
        @if (count() !== null && count() !== "") {
          <span class="ft-n">{{ count() }}</span>
        }
        @if (actionLabel()) {
          <button type="button" data-f [attr.data-k]="actionKey()" class="ft-more" (click)="action.emit()">
            {{ actionLabel() }}
          </button>
        }
      </div>
    }
    <ng-content />
  `,
  host: { class: "ft-section" },
})
export class SectionComponent {
  readonly heading = input("");
  readonly count = input<string | number | null>(null);
  /** 1 for the page title, 2 for a group inside a page. */
  readonly level = input<1 | 2>(2);
  readonly actionLabel = input("");
  /** Focus key of the action button; must be unique on the page. */
  readonly actionKey = input("more");
  readonly action = output<void>();
}

/** A set of channels, films or series in one of the layouts. */
@Component({
  selector: "ft-collection",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [TileComponent, PosterComponent, ChannelRowComponent],
  template: `
    @switch (layout()) {
      @case ("rows") {
        <div class="ft-rows">
          @for (item of list(); track item.channel.id) {
            <ft-channel-row [channel]="item.channel" [k]="k()" [sub]="item.sub ?? ''" />
          }
        </div>
      }
      @case ("tiles") {
        <div class="ft-tiles">
          @for (item of list(); track item.channel.id) {
            <button
              ftTile
              [channel]="item.channel"
              [k]="k()"
              [sub]="item.sub ?? ''"
              [percent]="item.percent ?? null"
              [poster]="kind(item.channel) !== 'live'"
            ></button>
          }
        </div>
      }
      @default {
        <div class="ft-grid" [class.ft-grid-one]="layout() === 'poster-line'">
          @for (item of list(); track item.channel.id) {
            <button ftPoster [channel]="item.channel" [k]="k()" [sub]="item.sub ?? ''"></button>
          }
        </div>
      }
    }
  `,
  host: { class: "block" },
})
export class CollectionComponent {
  readonly items = input.required<readonly (Channel | CollectionItem)[]>();
  readonly layout = input.required<CollectionLayout>();
  /** Focus key prefix; keys must be unique on the page. */
  readonly k = input.required<string>();
  protected readonly kind = kindOf;
  protected readonly list = computed<CollectionItem[]>(() =>
    this.items().map((item) => ("channel" in item ? item : { channel: item })),
  );
}

/** Placeholder shapes while a collection loads. */
@Component({
  selector: "ft-collection-skeleton",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @switch (layout()) {
      @case ("rows") {
        <div class="ft-rows">
          @for (_ of slots(); track $index) {
            <div class="ft-skeleton-row"><div class="ft-skeleton ft-skeleton-art"></div><div class="ft-skeleton ft-skeleton-line"></div></div>
          }
        </div>
      }
      @case ("tiles") {
        <div class="ft-tiles">
          @for (_ of slots(); track $index) {
            <div class="ft-skeleton ft-skeleton-tile"></div>
          }
        </div>
      }
      @default {
        <div class="ft-grid" [class.ft-grid-one]="layout() === 'poster-line'">
          @for (_ of slots(); track $index) {
            <div class="ft-skeleton ft-skeleton-poster"></div>
          }
        </div>
      }
    }
  `,
  host: { class: "block", "aria-hidden": "true" },
})
export class CollectionSkeletonComponent {
  readonly layout = input.required<CollectionLayout>();
  readonly count = input(12);
  protected readonly slots = computed(() => Array.from({ length: this.count() }));
}

/** Something failed: the message, a way to try again and optionally the details. */
@Component({
  selector: "ft-notice",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <span>{{ message() }}</span>
    @if (retryLabel()) {
      <button type="button" data-f [attr.data-k]="k()" class="ft-btn ft-btn-small" (click)="retry.emit()">{{ retryLabel() }}</button>
    }
    @if (detailsLabel()) {
      <button type="button" data-f [attr.data-k]="k() + 'details'" class="ft-more ft-more-inline" (click)="details.emit()">{{ detailsLabel() }}</button>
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

/** Nothing to show: a heading, a sentence, and whatever actions are projected. */
@Component({
  selector: "ft-empty",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (level() === 1) {
      <h1 class="ft-empty-title">{{ heading() }}</h1>
    } @else {
      <h2 class="ft-empty-title">{{ heading() }}</h2>
    }
    @if (text()) {
      <p class="ft-empty-text">{{ text() }}</p>
    }
    <ng-content />
  `,
  host: { class: "ft-empty" },
})
export class EmptyComponent {
  readonly heading = input.required<string>();
  readonly text = input("");
  readonly level = input<1 | 2>(2);
}
