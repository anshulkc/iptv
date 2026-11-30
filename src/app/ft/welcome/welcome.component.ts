import { ChangeDetectionStrategy, Component, computed, inject, signal } from "@angular/core";
import { ActivatedRoute, Router } from "@angular/router";
import { LatestGuard } from "../../home/search-pipeline";
import { FamilyCount, LivePrefsService, PrefixCount, TeamCount, shortestSpelling } from "../data/live-prefs.service";
import { FocusService } from "../focus/focus.service";
import { handlePageKey } from "../focus/page-keys";
import { useFtLook } from "../ft-look";
import { GroupComponent } from "../ui/basics";
import { familyLabel, tidyCase } from "../ui/describe";
import { PickerComponent, PickerOption } from "../ui/picker";

/** How many choices of a sort are offered before "More…". */
const OFFERED = 10;
const TEAM_DEBOUNCE_MS = 220;

/**
 * "What you watch": countries, channel families, and teams or people to
 * follow. Shown once after the first import and reachable from Settings.
 * Everything is optional; it only decides what Live shows first.
 */
@Component({
  selector: "ft-welcome",
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [GroupComponent, PickerComponent],
  template: `
    <main class="ft-col">
      <h1 class="ft-title">What you watch</h1>
      <p class="ft-fix ft-lead">This decides what Live shows first. Search always covers everything. All of it can be skipped, and changed later in Settings.</p>

      <ft-group label="Countries" sub="and languages">
        <div class="ft-nar ft-nar-top">
          @for (chip of countryChips(); track chip.key) {
            <button type="button" data-f [attr.data-k]="'wc' + chip.key" class="ft-fc" [attr.aria-pressed]="chip.on" (click)="toggleCountry(chip.key)">{{ chip.label }}</button>
          }
          <button type="button" data-f data-k="wcmore" class="ft-fc ft-fc-plain" [attr.aria-expanded]="open() === 'country'" (click)="toggle('country')">More…</button>
        </div>
        @if (open() === "country") {
          <ft-picker placeholder="Type to find a country or language" [options]="countryOptions()" (pick)="toggleCountry($event)" (done)="close('wcmore')" />
        }
      </ft-group>

      <ft-group label="Sports" sub="and channel families">
        <div class="ft-nar ft-nar-top">
          @for (chip of familyChips(); track chip.key) {
            <button type="button" data-f [attr.data-k]="'wf' + chip.key" class="ft-fc" [attr.aria-pressed]="chip.on" (click)="toggleFamily(chip.key)">{{ chip.label }}</button>
          } @empty {
            <span class="ft-help">None found for these countries yet.</span>
          }
          @if (families().length > familyChips().length) {
            <button type="button" data-f data-k="wfmore" class="ft-fc ft-fc-plain" [attr.aria-expanded]="open() === 'family'" (click)="toggle('family')">More…</button>
          }
        </div>
        @if (open() === "family") {
          <ft-picker placeholder="Type to find a sport or channel family" [options]="familyOptions()" (pick)="toggleFamily($event)" (done)="close('wfmore')" />
        }
      </ft-group>

      <ft-group label="Teams" sub="and people you follow">
        <div class="ft-nar ft-nar-top">
          @for (team of teams(); track team) {
            <button type="button" data-f [attr.data-k]="'wt' + team" class="ft-fc" aria-pressed="true" (click)="toggleTeam(team)">{{ tidy(team) }}</button>
          }
          <button type="button" data-f data-k="wtmore" class="ft-fc ft-fc-plain" [attr.aria-expanded]="open() === 'team'" (click)="toggle('team')">
            {{ teams().length ? "Add another…" : "Find a team or a name…" }}
          </button>
        </div>
        @if (open() === "team") {
          <ft-picker
            placeholder="Type a team or a name"
            [options]="teamOptions()"
            [remote]="true"
            [empty]="teamQuery() ? 'No event names that.' : 'Start typing: a team, a fighter, a driver.'"
            (queryChange)="findTeams($event)"
            (pick)="toggleTeam($event)"
            (done)="close('wtmore')"
          />
        }
      </ft-group>

      <div class="ft-acts ft-acts-end">
        <button type="button" data-f data-k="done" class="ft-btn-pri" [disabled]="saving()" (click)="done()">Done</button>
        <button type="button" data-f data-k="skip" class="ft-act" (click)="leave()">{{ fromSettings ? "Cancel" : "Skip for now" }}</button>
      </div>
    </main>
  `,
  host: {
    class: "ft-app",
    "data-zone": "content",
    "(document:keydown)": "onKeyDown($event)",
    "(document:mousedown)": "onMouseDown()",
  },
})
export class WelcomeComponent {
  private router = inject(Router);
  private route = inject(ActivatedRoute);
  private prefs = inject(LivePrefsService);
  private focus = inject(FocusService);
  private guard = new LatestGuard();
  private teamTimer?: ReturnType<typeof setTimeout>;

  protected readonly fromSettings = this.route.snapshot.queryParamMap.get("from") === "settings";
  protected readonly open = signal<"country" | "family" | "team" | null>(null);
  protected readonly saving = signal(false);

  /** The choices being made; saved on Done. */
  protected readonly countries = signal<string[]>([]);
  protected readonly chosenFamilies = signal<string[]>([]);
  protected readonly teams = signal<string[]>([]);

  private readonly allPrefixes = signal<PrefixCount[]>([]);
  protected readonly families = signal<FamilyCount[]>([]);
  private readonly foundTeams = signal<TeamCount[]>([]);
  protected readonly teamQuery = signal("");

  /** Chosen first, then the largest. */
  protected readonly countryChips = computed(() => {
    const chosen = this.countries();
    const largest = this.allPrefixes()
      .map((entry) => entry.prefix)
      .filter((prefix) => !chosen.includes(prefix));
    return [...chosen, ...largest].slice(0, Math.max(OFFERED, chosen.length)).map((prefix) => ({ key: prefix, label: prefix, on: chosen.includes(prefix) }));
  });
  protected readonly countryOptions = computed<PickerOption[]>(() => {
    const chosen = this.countries();
    return this.allPrefixes().map((entry) => ({ key: entry.prefix, label: entry.prefix, on: chosen.includes(entry.prefix), note: entry.channels.toLocaleString() }));
  });
  /** Chosen first, then the busiest for the chosen countries. */
  protected readonly familyChips = computed(() => {
    const chosen = this.chosenFamilies();
    const busiest = this.families()
      .map((family) => family.name)
      .filter((name) => !chosen.includes(name));
    return [...chosen, ...busiest].slice(0, Math.max(OFFERED, chosen.length)).map((name) => ({ key: name, label: familyLabel(name), on: chosen.includes(name) }));
  });
  protected readonly familyOptions = computed<PickerOption[]>(() => {
    const chosen = this.chosenFamilies();
    return this.families().map((family) => ({ key: family.name, label: familyLabel(family.name), on: chosen.includes(family.name) }));
  });
  /**
   * One choice per team: spellings that name the same team ("WARRIORS",
   * "GOLDEN STATE WARRIORS") are offered once, and the shortest is stored,
   * so that following it matches every spelling.
   */
  protected readonly teamOptions = computed<PickerOption[]>(() => {
    const names = this.foundTeams().map((team) => team.name);
    const chosen = this.teams();
    const longest = new Map<string, string>();
    for (const name of names) {
      const key = shortestSpelling(name, names);
      const shown = longest.get(key);
      if (!shown || name.length > shown.length) longest.set(key, name);
    }
    return [...longest.entries()].map(([key, shown]) => ({ key, label: tidyCase(shown), on: chosen.includes(key) }));
  });

  constructor() {
    useFtLook();
    this.start();
  }

  private async start() {
    try {
      const suggestions = await this.prefs.suggest();
      const saved = suggestions.preferences;
      const fresh = !saved.preferred_prefixes.length && !saved.followed_families.length && !saved.followed_teams.length;
      this.allPrefixes.set(suggestions.prefixes);
      // Nothing chosen yet: start from the system's country.
      this.countries.set(fresh ? suggestions.country_prefixes : saved.preferred_prefixes);
      this.chosenFamilies.set(saved.followed_families);
      this.teams.set(saved.followed_teams);
      this.families.set(suggestions.families);
      this.loadFamilies();
    } catch (e) {
      console.error(e);
    }
  }

  /** The families present for the chosen countries, busiest first. */
  private async loadFamilies() {
    const token = this.guard.next();
    try {
      const followable = await this.prefs.followable({ prefixes: this.countries(), limit: 200 });
      if (!this.guard.isCurrent(token)) return;
      this.families.set([...followable.families].sort((a, b) => b.events - a.events));
      if (!this.allPrefixes().length) this.allPrefixes.set(followable.prefixes);
    } catch (e) {
      console.error(e);
    }
  }

  protected tidy = tidyCase;

  protected toggle(which: "country" | "family" | "team") {
    this.open.update((open) => (open === which ? null : which));
  }

  protected close(returnTo: string) {
    this.open.set(null);
    requestAnimationFrame(() => this.focus.focus(this.focus.byKey(returnTo)));
  }

  private flip(list: string[], name: string): string[] {
    return list.includes(name) ? list.filter((entry) => entry !== name) : [...list, name];
  }

  protected toggleCountry(prefix: string) {
    this.countries.update((list) => this.flip(list, prefix));
    this.loadFamilies();
  }

  protected toggleFamily(name: string) {
    this.chosenFamilies.update((list) => this.flip(list, name));
  }

  protected toggleTeam(name: string) {
    this.teams.update((list) => this.flip(list, name));
  }

  protected findTeams(text: string) {
    const query = text.trim();
    this.teamQuery.set(query);
    clearTimeout(this.teamTimer);
    if (query.length < 2) {
      this.foundTeams.set([]);
      return;
    }
    this.teamTimer = setTimeout(async () => {
      try {
        const followable = await this.prefs.followable({ teamQuery: query, limit: 40 });
        if (this.teamQuery() === query) this.foundTeams.set(followable.teams);
      } catch (e) {
        console.error(e);
      }
    }, TEAM_DEBOUNCE_MS);
  }

  protected async done() {
    this.saving.set(true);
    await this.prefs.save({ preferred_prefixes: this.countries(), followed_families: this.chosenFamilies(), followed_teams: this.teams() });
    this.saving.set(false);
    this.leave();
  }

  protected leave() {
    this.router.navigateByUrl(this.fromSettings ? "/settings" : "/");
  }

  protected onMouseDown() {
    delete document.body.dataset["kbd"];
  }

  protected onKeyDown(event: KeyboardEvent) {
    handlePageKey(event, this.focus, () => (this.open() ? this.open.set(null) : this.leave()));
  }
}
