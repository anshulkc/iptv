/**
 * Layout decisions the owner may still change. Each one is read in exactly
 * one place, named in the comment, so changing it here is the whole change.
 */
export const FT_OPTIONS = {
  /**
   * While a search is active the Home/Live/Movies/Series tabs become
   * All/Live/Movies/Series scopes with result counts. When false the tabs
   * stay navigation and every search shows all groups.
   * Read by: ShellComponent.selectTab.
   */
  tabsAreSearchScopes: true,

  /**
   * What Enter (or a click) does on a movie or a series: "details" opens the
   * side sheet, "play" starts a movie at once (a series always opens).
   * Read by: ActivationService.activate.
   */
  enterOnTitle: "details" as "details" | "play",

  /**
   * Moving keyboard focus through the category list switches the list on the
   * right at once. When false a category is only chosen with Enter.
   * Read by: BrowseViewComponent.onCategoryFocus.
   */
  categoryFocusSwitchesList: true,

  /**
   * Home rows are drawn as compact tiles ("tiles") or as poster cards for
   * film and series rows ("posters").
   * Read by: HomeViewComponent.
   */
  homeRowStyle: "tiles" as "tiles" | "posters",

  /**
   * Home shows favourite films and series as a single line of posters under
   * the tile rows.
   * Read by: HomeViewComponent.
   */
  homeMyListLine: true,

  /** How many recent searches are remembered. Read by: SearchService. */
  recentSearches: 5,

  /** How many live results the grouped search shows before "Show all". */
  groupedLiveResults: 4,
} as const;
