import { Injectable, computed, inject, signal } from "@angular/core";
import { ErrorService } from "../../error.service";
import { invoke } from "../../ipc";
import { CatalogService } from "./catalog.service";

/** What the user said they watch. Names are in the provider's spelling. */
export interface LivePreferences {
  preferred_prefixes: string[];
  followed_families: string[];
  followed_teams: string[];
}

export interface PrefixCount {
  prefix: string;
  channels: number;
  events: number;
}

export interface FamilyCount {
  name: string;
  events: number;
  live: number;
  upcoming: number;
}

export interface TeamCount {
  name: string;
  upcoming: number;
  channels: number;
}

export interface Weighted {
  name: string;
  score: number;
  plays: number;
}

export interface Suggestions {
  country_prefixes: string[];
  prefixes: PrefixCount[];
  families: FamilyCount[];
  learned: { prefixes: Weighted[]; families: Weighted[]; teams: Weighted[] };
  preferences: LivePreferences;
}

export interface Followable {
  prefixes: PrefixCount[];
  families: FamilyCount[];
  teams: TeamCount[];
}

const NONE: LivePreferences = { preferred_prefixes: [], followed_families: [], followed_teams: [] };

const words = (name: string) => name.toUpperCase().split(/[^A-Z0-9À-Ý]+/).filter(Boolean);

/** True when every word of `team` is a word of `title`: "WARRIORS" is in "GOLDEN STATE WARRIORS @ LA CLIPPERS". */
export function namesTeam(title: string, team: string): boolean {
  const have = new Set(words(title));
  const need = words(team);
  return need.length > 0 && need.every((word) => have.has(word));
}

/** The two sides of "A @ B" or "A VS B"; empty for titles that are not a match-up. */
export function teamsOf(title: string): string[] {
  const sides = title
    .split(/\s+(?:@|VS\.?|V)\s+/i)
    .map((side) => side.replace(/^.*:\s*/, "").trim())
    .filter(Boolean);
  return sides.length === 2 ? sides : [];
}

/**
 * Of several spellings of one team ("WARRIORS", "GOLDEN STATE WARRIORS"),
 * the shortest that still names it: following that one matches them all.
 */
export function shortestSpelling(name: string, known: readonly string[]): string {
  const within = known.filter((other) => other !== name && namesTeam(name, other));
  return [...within, name].sort((a, b) => words(a).length - words(b).length || a.length - b.length)[0];
}

/** The country to suggest first: from the system's locale. */
export function systemCountry(): string {
  return navigator.language || "";
}

/**
 * The user's Live preferences: countries, channel families and teams. Live
 * lists put these first; search always covers everything.
 */
@Injectable({ providedIn: "root" })
export class LivePrefsService {
  private catalog = inject(CatalogService);
  private error = inject(ErrorService);
  private readonly current = signal<LivePreferences>(NONE);
  readonly preferences = this.current.asReadonly();
  /** Nothing has been set: lists fall back on what is big right now. */
  readonly unset = computed(() => {
    const p = this.current();
    return !p.preferred_prefixes.length && !p.followed_families.length && !p.followed_teams.length;
  });
  /** Bumped when preferences change, so personalised lists are asked again. */
  readonly revision = signal(0);
  private loading?: Promise<void>;

  load(): Promise<void> {
    this.loading ??= invoke<LivePreferences>("get_live_preferences").then(
      (preferences) => this.current.set({ ...NONE, ...preferences }),
      (e) => {
        console.error(e);
        this.loading = undefined;
      },
    );
    return this.loading;
  }

  async save(preferences: LivePreferences): Promise<void> {
    const before = this.current();
    this.current.set(preferences);
    try {
      this.current.set({ ...NONE, ...(await invoke<LivePreferences>("set_live_preferences", { preferences })) });
      this.revision.update((revision) => revision + 1);
    } catch (e) {
      this.current.set(before);
      this.error.handleError(e, "Could not save what you watch");
    }
  }

  followsTeam(title: string): string | undefined {
    return this.current().followed_teams.find((team) => namesTeam(title, team));
  }

  followsFamily(family: string): boolean {
    return this.current().followed_families.includes(family);
  }

  private toggle(key: keyof LivePreferences, name: string, on: boolean) {
    const now = this.current();
    const list = now[key].filter((entry) => entry !== name);
    return this.save({ ...now, [key]: on ? [...list, name] : list });
  }

  setPrefix(prefix: string, on: boolean) {
    return this.toggle("preferred_prefixes", prefix, on);
  }

  setFamily(family: string, on: boolean) {
    return this.toggle("followed_families", family, on);
  }

  /** Follows a team under its shortest spelling in the catalogue, so every spelling matches. */
  async followTeam(name: string): Promise<void> {
    let spelling = name;
    try {
      const last = words(name).at(-1) ?? name;
      const { teams } = await this.followable({ teamQuery: last, limit: 50 });
      spelling = shortestSpelling(name, teams.map((team) => team.name));
    } catch (e) {
      console.error(e);
    }
    await this.toggle("followed_teams", spelling, true);
  }

  unfollowTeam(name: string) {
    return this.toggle("followed_teams", name, false);
  }

  async suggest(): Promise<Suggestions> {
    const request = { source_ids: await this.catalog.enabledSourceIds(), country: systemCountry() || null };
    return invoke<Suggestions>("suggest_live_preferences", { request });
  }

  async followable(options: { prefixes?: readonly string[]; teamQuery?: string; limit?: number } = {}): Promise<Followable> {
    const request = {
      source_ids: await this.catalog.enabledSourceIds(),
      prefixes: options.prefixes?.length ? [...options.prefixes] : undefined,
      team_query: options.teamQuery || null,
      limit: options.limit ?? null,
    };
    return invoke<Followable>("list_followable", { request });
  }
}
