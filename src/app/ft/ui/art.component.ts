import { ChangeDetectionStrategy, Component, computed, input, linkedSignal } from "@angular/core";
import { TMDB_POSTER_SIZE, TMDB_TILE_SIZE, nameInitials, tileImageUrl } from "../../channel-tile/tile-image";

/**
 * A channel logo or a poster. Shows the image when there is one that loads,
 * otherwise the name's initials on a tint derived from the name.
 * The size comes from the classes the parent puts on it.
 */
@Component({
  selector: "ft-art",
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (src(); as url) {
      <img
        [src]="url"
        alt=""
        loading="lazy"
        decoding="async"
        class="size-full"
        [class.object-cover]="shape() === 'poster'"
        [class.object-contain]="shape() === 'logo'"
        (error)="onError()"
      />
    } @else {
      <span aria-hidden="true">{{ initials() }}</span>
    }
  `,
  host: {
    class: "ft-art",
    "[class.ft-art-poster]": "shape() === 'poster'",
    "[class.ft-art-image]": "!!src()",
    "[style.--h]": "hue()",
  },
})
export class ArtComponent {
  readonly image = input<string | undefined | null>();
  readonly name = input<string | undefined | null>();
  readonly shape = input<"logo" | "poster">("logo");

  readonly initials = computed(() => nameInitials(this.name()));
  readonly hue = computed(() => {
    let hue = 0;
    for (const char of this.name() ?? "") hue = (hue * 31 + char.charCodeAt(0)) % 360;
    return hue;
  });
  /** 0: resized URL, 1: the provider's own URL, 2: no image. Starts over for a new image. */
  private readonly stage = linkedSignal({ source: this.image, computation: () => 0 });
  readonly src = computed(() => {
    const original = this.image()?.trim() || undefined;
    if (!original || this.stage() >= 2) return undefined;
    const resized = tileImageUrl(original, this.shape() === "poster" ? TMDB_POSTER_SIZE : TMDB_TILE_SIZE);
    if (this.stage() === 0) return resized;
    return resized === original ? undefined : original;
  });

  onError() {
    this.stage.update((stage) => stage + 1);
  }
}
