import { Injectable, computed, effect, signal } from "@angular/core";

/** What the user chose: follow the OS, or one of the two looks. */
export type ThemeChoice = "system" | "light" | "dark";

const KEY = "ft.theme";

function stored(): ThemeChoice {
  try {
    const value = localStorage.getItem(KEY);
    return value === "light" || value === "dark" ? value : "system";
  } catch {
    return "system";
  }
}

/**
 * Light or dark. Follows the OS setting unless the user chose one in
 * Settings. The result is written to <html data-theme="…"> (which the
 * tokens in tailwind.css read) and as the "dark" class the spartan
 * components use.
 */
@Injectable({ providedIn: "root" })
export class ThemeService {
  private readonly media = window.matchMedia("(prefers-color-scheme: dark)");
  private readonly osDark = signal(this.media.matches);
  readonly choice = signal<ThemeChoice>(stored());
  readonly dark = computed(() => (this.choice() === "system" ? this.osDark() : this.choice() === "dark"));

  constructor() {
    this.media.addEventListener("change", (event) => this.osDark.set(event.matches));
    effect(() => {
      const root = document.documentElement;
      root.dataset["theme"] = this.dark() ? "dark" : "light";
      root.classList.toggle("dark", this.dark());
    });
  }

  choose(choice: ThemeChoice) {
    this.choice.set(choice);
    try {
      if (choice === "system") localStorage.removeItem(KEY);
      else localStorage.setItem(KEY, choice);
    } catch {
      // Without storage the choice lasts for the session.
    }
  }
}
