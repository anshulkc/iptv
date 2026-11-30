import { DestroyRef, inject } from "@angular/core";
import { ThemeService } from "./theme.service";

let users = 0;

/**
 * Switches the page to the new look for as long as the calling component
 * lives. Counted, so that moving between two such components (one is created
 * before the other is destroyed) does not drop the look in between.
 * Call in a constructor or field initializer.
 */
export function useFtLook(): void {
  const root = document.documentElement;
  // Light or dark is ThemeService's business; creating it applies the choice.
  inject(ThemeService);
  if (users++ === 0) root.classList.add("ft");
  inject(DestroyRef).onDestroy(() => {
    if (--users === 0) root.classList.remove("ft");
  });
}
