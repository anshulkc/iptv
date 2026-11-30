/**
 * Replies of the real backend, captured from a copy of a real catalog by
 * the ignored Rust test `capture_real_copy_replies`
 * (src-tauri/src/ipc_contract_tests.rs), a few items per call. Stream and
 * image addresses were replaced before writing; nothing from the sources
 * table is included. Regenerate with that test rather than editing by hand.
 */
export const REAL_REPLIES: Record<string, unknown> = {
  "browse_facets": {
    "facets": {
      "categories": [
        {
          "count": 4419,
          "id": 430,
          "name": "VOD | PORTUGAL"
        },
        {
          "count": 3623,
          "id": 417,
          "name": "VOD | FR - LATEST MOVIES"
        },
        {
          "count": 3610,
          "id": 414,
          "name": "VOD | TURKISH"
        },
        {
          "count": 3228,
          "id": 407,
          "name": "VOD | SPANISH"
        }
      ],
      "has_4k": true,
      "prefixes": [
        {
          "count": 15934,
          "prefix": "EN"
        },
        {
          "count": 11722,
          "prefix": "FR"
        },
        {
          "count": 9208,
          "prefix": "DE"
        },
        {
          "count": 5823,
          "prefix": "IN"
        }
      ]
    },
    "items": [
      {
        "favorite": false,
        "group": null,
        "group_id": 431,
        "hidden": false,
        "id": 187166,
        "image": "https://example.invalid/image.png",
        "media_type": 1,
        "name": "#1 Cheerleader Camp - 2010",
        "quality": [],
        "source_id": 1,
        "stream_id": 83001,
        "tags": [],
        "title": "#1 Cheerleader Camp",
        "url": "http://example.invalid/stream",
        "variant_count": 1,
        "variant_label": "",
        "year": 2010
      }
    ],
    "offset": 0,
    "total": 100188
  },
  "browse_live": {
    "items": [
      {
        "favorite": false,
        "group": null,
        "group_id": 1,
        "hidden": false,
        "id": 1,
        "image": "https://example.invalid/image.png",
        "media_type": 0,
        "name": "##### FORMULA 1 #####",
        "quality": [],
        "source_id": 1,
        "stream_id": 1311304,
        "tags": [],
        "title": "##### FORMULA 1",
        "tv_archive": false,
        "url": "http://example.invalid/stream",
        "variant_count": 1,
        "variant_label": ""
      },
      {
        "always_on": true,
        "favorite": false,
        "group": null,
        "group_id": 1,
        "hidden": false,
        "id": 2,
        "image": "https://example.invalid/image.png",
        "media_type": 0,
        "name": "F1 - F1 TV - RACE TRACKER FEED FHD",
        "prefix": "F1",
        "quality": [
          "FHD"
        ],
        "source_id": 1,
        "stream_id": 1171969,
        "tags": [],
        "title": "F1 TV - RACE TRACKER FEED",
        "tv_archive": false,
        "url": "http://example.invalid/stream",
        "variant_count": 1,
        "variant_label": "F1 · FHD"
      },
      {
        "always_on": true,
        "favorite": false,
        "group": null,
        "group_id": 1,
        "hidden": false,
        "id": 3,
        "image": "https://example.invalid/image.png",
        "media_type": 0,
        "name": "F1 - F1 TV - UHD FEED FHD",
        "prefix": "F1",
        "quality": [
          "FHD"
        ],
        "source_id": 1,
        "stream_id": 1171970,
        "tags": [],
        "title": "F1 TV - UHD FEED",
        "tv_archive": false,
        "url": "http://example.invalid/stream",
        "variant_count": 1,
        "variant_label": "F1 · FHD"
      }
    ],
    "offset": 0,
    "total": 25541
  },
  "browse_movie": {
    "items": [
      {
        "favorite": false,
        "group": null,
        "group_id": 431,
        "hidden": false,
        "id": 187166,
        "image": "https://example.invalid/image.png",
        "media_type": 1,
        "name": "#1 Cheerleader Camp - 2010",
        "quality": [],
        "source_id": 1,
        "stream_id": 83001,
        "tags": [],
        "title": "#1 Cheerleader Camp",
        "url": "http://example.invalid/stream",
        "variant_count": 1,
        "variant_label": "",
        "year": 2010
      },
      {
        "favorite": false,
        "group": null,
        "group_id": 569,
        "hidden": false,
        "id": 170626,
        "image": "https://example.invalid/image.png",
        "media_type": 1,
        "name": "04 - The Godfather 2 - 1974 [multi sub]",
        "prefix": "04",
        "quality": [],
        "source_id": 1,
        "stream_id": 157661,
        "tags": [
          "multi sub"
        ],
        "title": "The Godfather 2",
        "url": "http://example.invalid/stream",
        "variant_count": 1,
        "variant_label": "04 · multi sub",
        "year": 1974
      },
      {
        "favorite": false,
        "group": null,
        "group_id": 569,
        "hidden": false,
        "id": 170724,
        "image": "https://example.invalid/image.png",
        "media_type": 1,
        "name": "102- Heat - 1995 [Multi Sub]",
        "quality": [],
        "source_id": 1,
        "stream_id": 157563,
        "tags": [
          "Multi Sub"
        ],
        "title": "102- Heat",
        "url": "http://example.invalid/stream",
        "variant_count": 1,
        "variant_label": "Multi Sub",
        "year": 1995
      }
    ],
    "offset": 0,
    "total": 100188
  },
  "browse_series": {
    "items": [
      {
        "favorite": false,
        "group": null,
        "group_id": 595,
        "hidden": false,
        "id": 230361,
        "image": "https://example.invalid/image.png",
        "media_type": 2,
        "name": "'EN - Allo 'Allo!",
        "quality": [],
        "source_id": 1,
        "tags": [],
        "title": "'EN - Allo 'Allo!",
        "url": "17298",
        "variant_count": 1,
        "variant_label": ""
      },
      {
        "favorite": false,
        "group": null,
        "group_id": 586,
        "hidden": false,
        "id": 194315,
        "image": "https://example.invalid/image.png",
        "media_type": 2,
        "name": "ALB -  Lada Gold",
        "prefix": "ALB",
        "quality": [],
        "source_id": 1,
        "tags": [],
        "title": "Lada Gold",
        "url": "56158",
        "variant_count": 1,
        "variant_label": "ALB"
      },
      {
        "favorite": false,
        "group": null,
        "group_id": 586,
        "hidden": false,
        "id": 193071,
        "image": "https://example.invalid/image.png",
        "media_type": 2,
        "name": "ALB - 11.22.63",
        "prefix": "ALB",
        "quality": [],
        "source_id": 1,
        "tags": [],
        "title": "11.22.63",
        "url": "57486",
        "variant_count": 7,
        "variant_label": "ALB"
      }
    ],
    "offset": 0,
    "total": 29646
  },
  "get_home_rows": [],
  "get_live_preferences": {
    "followed_families": [],
    "followed_teams": [],
    "preferred_prefixes": []
  },
  "get_variants": {
    "channel_id": 170818,
    "variants": [
      {
        "favorite": false,
        "group": null,
        "group_id": 569,
        "hidden": false,
        "id": 170818,
        "image": "https://example.invalid/image.png",
        "media_type": 1,
        "name": "196 - Persona - 1966 [Multi sub]",
        "prefix": "196",
        "quality": [],
        "source_id": 1,
        "stream_id": 157469,
        "tags": [
          "Multi sub"
        ],
        "title": "Persona",
        "url": "http://example.invalid/stream",
        "variant_count": 2,
        "variant_label": "196 · Multi sub",
        "year": 1966
      },
      {
        "favorite": false,
        "group": null,
        "group_id": 447,
        "hidden": false,
        "id": 177585,
        "image": "https://example.invalid/image.png",
        "media_type": 1,
        "name": "SW - Persona - 1966",
        "prefix": "SW",
        "quality": [],
        "source_id": 1,
        "stream_id": 138996,
        "tags": [],
        "title": "Persona",
        "url": "http://example.invalid/stream",
        "variant_count": 2,
        "variant_label": "SW",
        "year": 1966
      }
    ]
  },
  "list_categories_0": [
    {
      "id": 1,
      "image": "https://example.invalid/image.png",
      "item_count": 42,
      "name": "VIP | FORMULA 1",
      "source_id": 1
    },
    {
      "id": 2,
      "image": "https://example.invalid/image.png",
      "item_count": 27,
      "name": "VIP | EUROLEAGUE",
      "source_id": 1
    },
    {
      "id": 3,
      "image": "https://example.invalid/image.png",
      "item_count": 41,
      "name": "VIP | PREMIER LEAGUE",
      "source_id": 1
    },
    {
      "id": 4,
      "image": "https://example.invalid/image.png",
      "item_count": 40,
      "name": "VIP | BUNDESLIGA",
      "source_id": 1
    }
  ],
  "list_categories_1": [
    {
      "id": 398,
      "image": "https://example.invalid/image.png",
      "item_count": 2100,
      "name": "VOD | AR - أفلام اجنبية جديدة",
      "source_id": 1
    },
    {
      "id": 399,
      "image": "https://example.invalid/image.png",
      "item_count": 549,
      "name": "VOD | AR - أفلام هندية",
      "source_id": 1
    },
    {
      "id": 400,
      "image": "https://example.invalid/image.png",
      "item_count": 1439,
      "name": "VOD | AR - أفلام اجنبي دراما",
      "source_id": 1
    },
    {
      "id": 401,
      "image": "https://example.invalid/image.png",
      "item_count": 190,
      "name": "VOD | AR - أفلام اجنبية اسيويه",
      "source_id": 1
    }
  ],
  "list_categories_2": [
    {
      "id": 571,
      "image": "https://example.invalid/image.png",
      "item_count": 1234,
      "name": "SRS | EN - NETFLIX",
      "source_id": 1
    },
    {
      "id": 572,
      "image": "https://example.invalid/image.png",
      "item_count": 1097,
      "name": "SRS | EN - NEW RELEASES",
      "source_id": 1
    },
    {
      "id": 573,
      "image": "https://example.invalid/image.png",
      "item_count": 1367,
      "name": "SRS | MULTI-LANG - NETFLIX",
      "source_id": 1
    },
    {
      "id": 574,
      "image": "https://example.invalid/image.png",
      "item_count": 295,
      "name": "SRS | FR - DOCUMENTAIRE",
      "source_id": 1
    }
  ],
  "list_events": {
    "families": [
      {
        "live": 14,
        "name": "DISNEY",
        "upcoming": 22
      },
      {
        "live": 13,
        "name": "PRIME",
        "upcoming": 13
      },
      {
        "live": 8,
        "name": "DAZN PPV",
        "upcoming": 0
      },
      {
        "live": 6,
        "name": "ESPN+",
        "upcoming": 8
      }
    ],
    "items": [
      {
        "event": {
          "ends_at_estimate": 1796019600,
          "slot": "DAZN PPV 48",
          "starts_at": 1796005200,
          "state": "live",
          "title": "RAIDERS @ BROWNS - NFL GAME PASS"
        },
        "favorite": false,
        "group": null,
        "group_id": 129,
        "hidden": false,
        "id": 10531,
        "image": "https://example.invalid/image.png",
        "media_type": 0,
        "name": "FR - DAZN PPV 48 : RAIDERS @ BROWNS - NFL GAME PASS – NOV 29 – 9:20 PM ET / NOV 30 – 2:20 AM UK",
        "prefix": "FR",
        "quality": [],
        "reason": "big_event",
        "source_id": 1,
        "stream_id": 1324302,
        "tags": [],
        "title": "RAIDERS @ BROWNS - NFL GAME PASS",
        "tv_archive": false,
        "url": "http://example.invalid/stream",
        "variant_count": 3,
        "variant_label": "DAZN PPV 48"
      },
      {
        "event": {
          "ends_at_estimate": 1796018400,
          "slot": "DISNEY 35",
          "starts_at": 1796004000,
          "state": "live",
          "title": "FÚTBOL MASCULINO NCAA - NC STATE @ #6 OREGON STATE (TERCERA RONDA)"
        },
        "favorite": false,
        "group": null,
        "group_id": 344,
        "hidden": false,
        "id": 23406,
        "image": "https://example.invalid/image.png",
        "media_type": 0,
        "name": "BR - DISNEY 35 : FÚTBOL MASCULINO NCAA - NC STATE @ #6 OREGON STATE (TERCERA RONDA) – NOV 29 – 9:00 PM ET / NOV 30 – 2:00 AM UK",
        "prefix": "BR",
        "quality": [],
        "reason": "big_event",
        "source_id": 1,
        "stream_id": 1482125,
        "tags": [],
        "title": "FÚTBOL MASCULINO NCAA - NC STATE @ #6 OREGON STATE (TERCERA RONDA)",
        "tv_archive": false,
        "url": "http://example.invalid/stream",
        "variant_count": 1,
        "variant_label": "DISNEY 35"
      },
      {
        "event": {
          "ends_at_estimate": 1796018400,
          "slot": "DISNEY 04",
          "starts_at": 1796004000,
          "state": "live",
          "title": "FÚTBOL MASCULINO NCAA - NC STATE @ #6 OREGON STATE (TERCERA RONDA)"
        },
        "favorite": false,
        "group": null,
        "group_id": 348,
        "hidden": false,
        "id": 24278,
        "image": "https://example.invalid/image.png",
        "media_type": 0,
        "name": "MX - DISNEY 04 : FÚTBOL MASCULINO NCAA - NC STATE @ #6 OREGON STATE (TERCERA RONDA) – NOV 29 – 9:00 PM ET / NOV 30 – 2:00 AM UK",
        "prefix": "MX",
        "quality": [],
        "reason": "big_event",
        "source_id": 1,
        "stream_id": 1476860,
        "tags": [],
        "title": "FÚTBOL MASCULINO NCAA - NC STATE @ #6 OREGON STATE (TERCERA RONDA)",
        "tv_archive": false,
        "url": "http://example.invalid/stream",
        "variant_count": 1,
        "variant_label": "DISNEY 04"
      },
      {
        "event": {
          "ends_at_estimate": 1796018400,
          "slot": "ESPN+ 181",
          "starts_at": 1796004000,
          "state": "live",
          "title": "NC STATE @ OREGON STATE (THIRD ROUND)"
        },
        "favorite": false,
        "group": null,
        "group_id": 40,
        "hidden": false,
        "id": 4039,
        "image": "https://example.invalid/image.png",
        "media_type": 0,
        "name": "US - ESPN+ 181 : NC STATE @ OREGON STATE (THIRD ROUND) NOV 29 – 9:00 PM ET / NOV 30 – 2:00 AM UK",
        "prefix": "US",
        "quality": [],
        "reason": "big_event",
        "source_id": 1,
        "stream_id": 234458,
        "tags": [],
        "title": "NC STATE @ OREGON STATE (THIRD ROUND)",
        "tv_archive": false,
        "url": "http://example.invalid/stream",
        "variant_count": 1,
        "variant_label": "ESPN+ 181"
      }
    ],
    "offset": 0,
    "total": 130
  },
  "list_followable": {
    "families": [
      {
        "events": 771,
        "live": 1,
        "name": "FLO",
        "upcoming": 357
      },
      {
        "events": 477,
        "live": 6,
        "name": "ESPN+",
        "upcoming": 302
      },
      {
        "events": 235,
        "live": 13,
        "name": "PRIME",
        "upcoming": 112
      },
      {
        "events": 227,
        "live": 0,
        "name": "VIAPLAY PPV",
        "upcoming": 0
      }
    ],
    "prefixes": [
      {
        "channels": 5877,
        "events": 1734,
        "prefix": "US"
      },
      {
        "channels": 1556,
        "events": 20,
        "prefix": "AR"
      },
      {
        "channels": 1402,
        "events": 73,
        "prefix": "ES"
      },
      {
        "channels": 1365,
        "events": 42,
        "prefix": "DE"
      }
    ],
    "teams": [
      {
        "channels": 1,
        "name": "PANTHERS",
        "upcoming": 10
      },
      {
        "channels": 1,
        "name": "BUCCANEERS",
        "upcoming": 8
      },
      {
        "channels": 0,
        "name": "CLEM",
        "upcoming": 7
      },
      {
        "channels": 0,
        "name": "COLU",
        "upcoming": 7
      }
    ]
  },
  "search_grouped": {
    "categories": [
      {
        "id": 40,
        "image": "https://example.invalid/image.png",
        "item_count": 602,
        "media_type": 0,
        "name": "AM | USA | ESPN PLUS",
        "source_id": 1
      }
    ],
    "groups": [
      {
        "items": [
          {
            "always_on": true,
            "favorite": false,
            "group": null,
            "group_id": 15,
            "hidden": false,
            "id": 619,
            "image": "https://example.invalid/image.png",
            "media_type": 0,
            "name": "VIP - ESPN 4K",
            "prefix": "VIP",
            "quality": [
              "4K"
            ],
            "source_id": 1,
            "stream_id": 1292167,
            "tags": [],
            "title": "ESPN",
            "tv_archive": false,
            "url": "http://example.invalid/stream",
            "variant_count": 1,
            "variant_label": "VIP · 4K"
          },
          {
            "always_on": true,
            "favorite": false,
            "group": null,
            "group_id": 20,
            "hidden": false,
            "id": 1247,
            "image": "https://example.invalid/image.png",
            "media_type": 0,
            "name": "US - ESPN HD ◉",
            "prefix": "US",
            "quality": [
              "HD"
            ],
            "source_id": 1,
            "stream_id": 71936,
            "tags": [],
            "title": "ESPN",
            "tv_archive": true,
            "url": "http://example.invalid/stream",
            "variant_count": 2,
            "variant_label": "US · HD"
          },
          {
            "always_on": true,
            "favorite": false,
            "group": null,
            "group_id": 48,
            "hidden": false,
            "id": 5601,
            "image": "https://example.invalid/image.png",
            "media_type": 0,
            "name": "LAT - ESPN HD",
            "prefix": "LAT",
            "quality": [
              "HD"
            ],
            "source_id": 1,
            "stream_id": 325564,
            "tags": [],
            "title": "ESPN",
            "tv_archive": false,
            "url": "http://example.invalid/stream",
            "variant_count": 4,
            "variant_label": "LAT · HD"
          }
        ],
        "media_type": 0,
        "total": 655
      },
      {
        "items": [
          {
            "favorite": false,
            "group": null,
            "group_id": 460,
            "hidden": false,
            "id": 74147,
            "image": "https://example.invalid/image.png",
            "media_type": 1,
            "name": "UFC on ESPN 31: Font vs. Aldo - 2021",
            "quality": [],
            "source_id": 1,
            "stream_id": 1152778,
            "tags": [],
            "title": "UFC on ESPN 31: Font vs. Aldo",
            "url": "http://example.invalid/stream",
            "variant_count": 1,
            "variant_label": "",
            "year": 2021
          },
          {
            "favorite": false,
            "group": null,
            "group_id": 460,
            "hidden": false,
            "id": 144502,
            "image": "https://example.invalid/image.png",
            "media_type": 1,
            "name": "UFC on ESPN 13: Kattar vs. Ige - 2020",
            "quality": [],
            "source_id": 1,
            "stream_id": 448243,
            "tags": [],
            "title": "UFC on ESPN 13: Kattar vs. Ige",
            "url": "http://example.invalid/stream",
            "variant_count": 1,
            "variant_label": "",
            "year": 2020
          },
          {
            "favorite": false,
            "group": null,
            "group_id": 460,
            "hidden": false,
            "id": 144504,
            "image": "https://example.invalid/image.png",
            "media_type": 1,
            "name": "UFC on ESPN 15: Munhoz vs. Edgar - 2020",
            "quality": [],
            "source_id": 1,
            "stream_id": 448221,
            "tags": [],
            "title": "UFC on ESPN 15: Munhoz vs. Edgar",
            "url": "http://example.invalid/stream",
            "variant_count": 1,
            "variant_label": "",
            "year": 2020
          }
        ],
        "media_type": 1,
        "total": 24
      },
      {
        "items": [
          {
            "favorite": false,
            "group": null,
            "group_id": 596,
            "hidden": false,
            "id": 195213,
            "image": "https://example.invalid/image.png",
            "media_type": 2,
            "name": "EN - ESPN Jeopardy!",
            "prefix": "EN",
            "quality": [],
            "source_id": 1,
            "tags": [],
            "title": "ESPN Jeopardy!",
            "url": "55177",
            "variant_count": 1,
            "variant_label": "EN"
          }
        ],
        "media_type": 2,
        "total": 1
      }
    ],
    "index_ready": true,
    "mode": "words",
    "query": "espn",
    "top": {
      "always_on": true,
      "favorite": false,
      "group": null,
      "group_id": 15,
      "hidden": false,
      "id": 619,
      "image": "https://example.invalid/image.png",
      "media_type": 0,
      "name": "VIP - ESPN 4K",
      "prefix": "VIP",
      "quality": [
        "4K"
      ],
      "source_id": 1,
      "stream_id": 1292167,
      "tags": [],
      "title": "ESPN",
      "tv_archive": false,
      "url": "http://example.invalid/stream",
      "variant_count": 1,
      "variant_label": "VIP · 4K"
    }
  },
  "suggest_live_preferences": {
    "country_prefixes": [
      "US"
    ],
    "families": [
      {
        "events": 771,
        "live": 1,
        "name": "FLO",
        "upcoming": 357
      },
      {
        "events": 477,
        "live": 6,
        "name": "ESPN+",
        "upcoming": 302
      },
      {
        "events": 100,
        "live": 1,
        "name": "PEACOCK",
        "upcoming": 41
      },
      {
        "events": 99,
        "live": 3,
        "name": "PARAMOUNT",
        "upcoming": 2
      }
    ],
    "learned": {
      "families": [],
      "prefixes": [],
      "teams": []
    },
    "preferences": {
      "followed_families": [],
      "followed_teams": [],
      "preferred_prefixes": []
    },
    "prefixes": [
      {
        "channels": 5877,
        "events": 1734,
        "prefix": "US"
      },
      {
        "channels": 1556,
        "events": 20,
        "prefix": "AR"
      },
      {
        "channels": 1402,
        "events": 73,
        "prefix": "ES"
      },
      {
        "channels": 1365,
        "events": 42,
        "prefix": "DE"
      }
    ]
  }
};
