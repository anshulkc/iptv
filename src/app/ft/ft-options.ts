/**
 * Decisions about behaviour and amounts that the owner may still change.
 * Each one is read in exactly one place, named in the comment.
 */
export const FT_OPTIONS = {
  /**
   * What Enter (or a click) does on a film or a series: "details" expands it
   * in place, "play" starts a film at once (a series always expands).
   * Read by: ActivationService.activate.
   */
  enterOnTitle: "details" as "details" | "play",

  /**
   * How many of the user's own things the empty search line shows per group.
   * Read by: HomeListComponent.
   */
  home: { continue: 6, usual: 3, favourites: 10, liveNow: 6, liveNowHours: 3, topCategories: 6, families: 6 },

  /**
   * How many results of each kind the search shows before "All N …".
   * Read by: SearchViewComponent.
   */
  searchGroupSize: 4,
} as const;
