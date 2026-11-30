//! The contract between the new interface (`src/app/ft/**`) and the backend.
//!
//! Every command that interface invokes is sent through Tauri's mock runtime
//! to the real handler, with a payload built the way the frontend builds it
//! (the literals are copied from the TypeScript; the file and line are named
//! at each call). The replies are checked for the fields the frontend reads.
//!
//! Commands that would reach a provider or start a player are not allowed to
//! get that far: see `commands_that_leave_the_machine_accept_their_arguments`.

use super::*;
use crate::sql::test_sql::{db_test, test_channel};
use crate::types::Season;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex as StdMutex};
use tauri::Listener;
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{
    INVOKE_KEY, MockRuntime, get_ipc_response, mock_builder, mock_context, noop_assets,
};
use tauri::webview::InvokeRequest;

type Webview = tauri::WebviewWindow<MockRuntime>;

/// An app with every command the new interface uses, except `delete_database`
/// (it ends the process), and the three that take no arguments and go straight
/// to the provider or the notification thread (`refresh_all`,
/// `get_all_expiries`, `on_start_check_epg`).
fn app() -> (tauri::App<MockRuntime>, Webview) {
    let app = mock_builder()
        .invoke_handler(tauri::generate_handler![
            get_settings,
            update_settings,
            get_sources,
            search,
            search_grouped,
            browse,
            list_events,
            get_home_rows,
            list_categories,
            get_variants,
            get_episodes,
            source_name_exists,
            get_m3u8,
            get_m3u8_from_link,
            get_xtream,
            add_custom_source,
            import,
            favorite_channel,
            unfavorite_channel,
            refresh_source,
            toggle_source,
            update_source,
            delete_source,
            clear_history,
            backup_favs,
            restore_favs,
            share_custom_source,
            hide_channel,
            remove_from_history,
            add_last_watched,
            play,
            cancel_play,
            get_epg,
            download,
            abort_download,
            enqueue_download,
            list_downloads,
            downloads_summary,
            pause_download,
            resume_download,
            retry_download,
            cancel_download,
            delete_download,
            play_download,
            reveal_download,
            open_downloads_folder,
            is_container,
            get_epg_ids,
            get_live_preferences,
            set_live_preferences,
            suggest_live_preferences,
            list_followable,
            hide_group,
            channel_exists,
            get_custom_channel_extra_data,
            add_custom_channel,
            edit_custom_channel,
            delete_custom_channel,
            share_custom_channel,
            group_auto_complete,
            group_exists,
            add_custom_group,
            edit_custom_group,
            group_not_empty,
            delete_custom_group,
            share_custom_group,
            stop_restream,
            share_restream,
            bulk_update,
        ])
        .build(mock_context(noop_assets()))
        .unwrap();
    app.manage(Mutex::new(AppState::default()));
    let webview = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    (app, webview)
}

/// Sends `payload` to `command` the way the webview does.
fn invoke(webview: &Webview, command: &str, payload: Value) -> Result<Value, Value> {
    get_ipc_response(
        webview,
        InvokeRequest {
            cmd: command.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: "http://tauri.localhost".parse().unwrap(),
            body: InvokeBody::Json(payload),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.to_string(),
        },
    )
    .map(|body| body.deserialize::<Value>().unwrap())
}

fn ok(webview: &Webview, command: &str, payload: Value) -> Value {
    invoke(webview, command, payload.clone())
        .unwrap_or_else(|e| panic!("{command} refused {payload}: {e}"))
}

/// The error of a call that must reach the command body and fail there.
/// Fails the test when Tauri rejected the arguments instead.
fn body_error(webview: &Webview, command: &str, payload: Value) -> String {
    let error = invoke(webview, command, payload.clone())
        .expect_err("the command was expected to fail in its body")
        .to_string();
    assert!(
        !is_argument_error(&error),
        "{command} did not accept {payload}: {error}"
    );
    error
}

fn is_argument_error(error: &str) -> bool {
    error.contains("invalid args") || error.contains("missing required key")
}

/// JSON does not carry `undefined`: a field the frontend leaves undefined is
/// simply absent. `None` here stands for that.
fn without_undefined(mut object: Value, fields: &[(&str, Option<Value>)]) -> Value {
    for (key, value) in fields {
        if let Some(value) = value {
            object[*key] = value.clone();
        }
    }
    object
}

fn is_string_or_null(value: &Value) -> bool {
    value.is_string() || value.is_null()
}

/// `Channel` as `src/app/models/channel.ts` reads it.
fn assert_channel(channel: &Value) {
    assert!(channel["name"].is_string(), "{channel}");
    assert!(channel["media_type"].is_u64(), "{channel}");
    assert!(channel["favorite"].is_boolean(), "{channel}");
    assert!(is_string_or_null(&channel["url"]), "{channel}");
    assert!(is_string_or_null(&channel["image"]), "{channel}");
    assert!(
        channel["hidden"].is_boolean() || channel["hidden"].is_null(),
        "{channel}"
    );
    for optional_number in ["id", "source_id", "group_id", "stream_id"] {
        let value = &channel[optional_number];
        assert!(value.is_i64() || value.is_null(), "{channel}");
    }
}

/// `Item` as `src/app/ft/models.ts` reads it.
fn assert_item(item: &Value) {
    assert_channel(item);
    assert!(item["id"].is_i64(), "{item}");
    assert!(item["source_id"].is_i64(), "{item}");
    assert!(item["title"].is_string(), "{item}");
    assert!(item["quality"].is_array(), "{item}");
    assert!(item["tags"].is_array(), "{item}");
    assert!(item["variant_label"].is_string(), "{item}");
    assert!(item["variant_count"].as_u64().unwrap() >= 1, "{item}");
    let object = item.as_object().unwrap();
    // Optional fields are left out, never sent as null.
    if let Some(prefix) = object.get("prefix") {
        assert!(prefix.is_string(), "{item}");
    }
    if let Some(year) = object.get("year") {
        assert!(year.is_u64(), "{item}");
    }
    if let Some(always_on) = object.get("always_on") {
        assert_eq!(always_on, &json!(true), "{item}");
    }
    if let Some(reason) = object.get("reason") {
        let known = ["team", "family", "history", "country", "big_event"];
        assert!(known.contains(&reason.as_str().unwrap()), "{item}");
    }
    if let Some(event) = object.get("event") {
        assert!(event["slot"].is_string(), "{item}");
        assert!(event["title"].is_string(), "{item}");
        let states = ["live", "upcoming", "ended", "unknown", "empty"];
        assert!(states.contains(&event["state"].as_str().unwrap()), "{item}");
        let event = event.as_object().unwrap();
        for seconds in ["starts_at", "ends_at_estimate"] {
            if let Some(value) = event.get(seconds) {
                assert!(value.is_i64(), "{item}");
            }
        }
        if let Some(note) = event.get("note") {
            assert!(note.is_string(), "{item}");
        }
        if let Some(inferred) = event.get("date_inferred") {
            assert_eq!(inferred, &json!(true), "{item}");
        }
    }
}

fn items(value: &Value) -> &Vec<Value> {
    value.as_array().expect("an array of items")
}

/// `NOV 29 – 07:00 PM GMT` for a unix time: how the provider writes a start.
fn written(unix: i64) -> String {
    chrono::DateTime::from_timestamp(unix, 0)
        .unwrap()
        .format("%b %d – %I:%M %p GMT")
        .to_string()
        .to_uppercase()
}

struct Catalog {
    source_id: i64,
    series_url: String,
    movies_group: i64,
    hidden_group: i64,
}

/// A small catalog under `source_id`: channels, an event on air with two
/// feeds, one starting later, a film in two versions, a series with one
/// season of two episodes, and two categories (one hidden).
fn seed(source_id: i64, tag: &str) -> Catalog {
    let now = chrono::Utc::now().timestamp();
    let on_air = written(now - 30 * 60);
    let later = written(now + 2 * 3600);
    let series_url = "424242".to_string();
    let live = [
        "US - ESPN HD".to_string(),
        "US - ESPN FHD".to_string(),
        "UK - BBC ONE FHD".to_string(),
        format!("US - NBA GAME 09 : HAWKS @ KNICKS {on_air}"),
        format!("US - NBA GAME 17 : HAWKS @ KNICKS (KNICKS IN-ARENA) {on_air}"),
        format!("US - UFC 03 : BFL 89 – {later}"),
        "US - NBA GAME 11 :".to_string(),
    ];
    let movies = [
        "EN - Joker - 2019",
        "FR - Joker - 2019 [4K]",
        "EN - Solo Film - 2001",
    ];
    sql::do_tx(|tx| {
        for (i, name) in live.iter().enumerate() {
            let url = format!("http://example.invalid/{tag}/live/{i}.ts");
            let mut channel = test_channel(name, &url, source_id, 0);
            channel.stream_id = Some(1000 + i as u64);
            sql::insert_channel(tx, channel)?;
        }
        for (i, name) in movies.iter().enumerate() {
            let url = format!("http://example.invalid/{tag}/movie/{i}.mkv");
            sql::insert_channel(tx, test_channel(name, &url, source_id, 1))?;
        }
        // A series keeps its own id in the url field.
        sql::insert_channel(
            tx,
            test_channel("EN - Dark Matter (2024)", &series_url, source_id, 2),
        )?;
        let season_id = sql::insert_season(
            tx,
            Season {
                id: None,
                name: "Season 1".to_string(),
                season_number: 1,
                image: None,
                series_id: 424242,
                source_id,
            },
        )?;
        for episode in 1..=2 {
            let url = format!("http://example.invalid/{tag}/episode/{episode}.mkv");
            let mut channel = test_channel(
                &format!("S01 E0{episode} - Part {episode}"),
                &url,
                source_id,
                1,
            );
            channel.series_id = Some(424242);
            channel.season_id = Some(season_id);
            channel.episode_num = Some(episode);
            sql::insert_channel(tx, channel)?;
        }
        sql::analyze(tx)
    })
    .unwrap();
    let conn = sql::get_conn().unwrap();
    let group = |name: &str, media_type: u8| {
        conn.execute(
            "INSERT INTO groups (name, source_id, media_type) VALUES (?, ?, ?)",
            rusqlite::params![name, source_id, media_type],
        )
        .unwrap();
        conn.last_insert_rowid()
    };
    let movies_group = group("VOD | EN - ACTION", 1);
    let hidden_group = group("VOD | XX - HIDDEN", 1);
    conn.execute(
        "UPDATE channels SET group_id = ? WHERE source_id = ? AND media_type = 1 AND series_id IS NULL",
        rusqlite::params![movies_group, source_id],
    )
    .unwrap();
    Catalog {
        source_id,
        series_url,
        movies_group,
        hidden_group,
    }
}

/// Adds the source the way `SetupViewComponent.submit` does for "Empty
/// custom list" (`catalog.service.ts:531`) and returns its id.
fn add_source(webview: &Webview, name: &str) -> i64 {
    // catalog.service.ts:512
    assert_eq!(
        ok(webview, "source_name_exists", json!({ "name": name })),
        json!(false)
    );
    assert_eq!(
        ok(webview, "add_custom_source", json!({ "name": name })),
        Value::Null
    );
    assert_eq!(
        ok(webview, "source_name_exists", json!({ "name": name })),
        json!(true)
    );
    find_source(webview, name)["id"].as_i64().unwrap()
}

fn find_source(webview: &Webview, name: &str) -> Value {
    // catalog.service.ts:192, settings-data.service.ts:22
    let sources = ok(webview, "get_sources", json!({}));
    items(&sources)
        .iter()
        .find(|source| source["name"] == name)
        .unwrap_or_else(|| panic!("no source named {name}"))
        .clone()
}

/// The settings rows as stored, to put back after a test that saves settings.
fn stored_settings() -> Vec<(String, Option<String>)> {
    let conn = sql::get_conn().unwrap();
    let mut statement = conn.prepare("SELECT key, value FROM settings").unwrap();
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn restore_settings(rows: &[(String, Option<String>)]) {
    let conn = sql::get_conn().unwrap();
    conn.execute("DELETE FROM settings", []).unwrap();
    for (key, value) in rows {
        conn.execute(
            "INSERT INTO settings (key, value) VALUES (?, ?)",
            rusqlite::params![key, value],
        )
        .unwrap();
    }
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "open-tv-test-contract-{}-{tag}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn settings_and_sources_round_trip_in_the_frontend_shapes() {
    let _guard = db_test();
    let (_app, webview) = app();
    let before = stored_settings();

    // catalog.service.ts:191, settings-data.service.ts:13. Every key is
    // present; a setting never saved is null (the frontend drops nulls before
    // laying the values over its defaults, settings-view.component.ts:147).
    let settings = ok(&webview, "get_settings", json!({}));
    let keys = [
        "recording_path",
        "mpv_params",
        "use_stream_caching",
        "default_view",
        "volume",
        "refresh_on_start",
        "restream_port",
        "enable_tray_icon",
        "zoom",
        "default_sort",
        "enable_hwdec",
        "always_ask_save",
        "enable_gpu",
        "enable_player_ui",
    ];
    for key in keys {
        assert!(settings.get(key).is_some(), "get_settings has no {key}");
    }

    // settings-data.service.ts:17 with the object of
    // settings-view.component.ts:180: the defaults (lines 63-73), what was
    // loaded, and the changed key. Unset text settings are left out.
    let saved = json!({ "settings": {
        "use_stream_caching": true,
        "volume": 85,
        "restream_port": 3000,
        "enable_tray_icon": true,
        "zoom": 110,
        "enable_hwdec": true,
        "always_ask_save": false,
        "enable_gpu": false,
        "enable_player_ui": true,
        "refresh_on_start": false
    }});
    assert_eq!(ok(&webview, "update_settings", saved), Value::Null);
    let settings = ok(&webview, "get_settings", json!({}));
    assert_eq!(settings["volume"], 85);
    assert_eq!(settings["zoom"], 110);
    assert_eq!(settings["restream_port"], 3000);
    assert_eq!(settings["always_ask_save"], false);
    assert_eq!(settings["refresh_on_start"], false);
    assert_eq!(settings["enable_player_ui"], true);
    // The whole reply can be sent back as it came, nulls included.
    assert_eq!(
        ok(&webview, "update_settings", json!({ "settings": settings })),
        Value::Null
    );
    // The number fields are whole and bounded on the Rust side (u8 / u16):
    // the screen only lets whole numbers in range through
    // (settings-view.component.ts:200-208), anything else is refused here.
    for bad in [json!({ "volume": 300 }), json!({ "zoom": 110.5 })] {
        let error = invoke(&webview, "update_settings", json!({ "settings": bad }))
            .unwrap_err()
            .to_string();
        assert!(is_argument_error(&error), "{error}");
    }
    restore_settings(&before);

    let name = "contract-sources";
    let source_id = add_source(&webview, name);
    let source = find_source(&webview, name);
    // What the frontend reads of a source (catalog.service.ts:196-202,
    // settings-view.component.html).
    assert_eq!(source["source_type"], 3);
    assert_eq!(source["enabled"], true);
    assert!(source["name"].is_string());
    assert!(source.get("last_updated").is_none_or(Value::is_i64));

    // settings-data.service.ts:45
    ok(
        &webview,
        "toggle_source",
        json!({ "value": false, "sourceId": source_id }),
    );
    assert_eq!(find_source(&webview, name)["enabled"], false);
    ok(
        &webview,
        "toggle_source",
        json!({ "value": true, "sourceId": source_id }),
    );

    // settings-data.service.ts:49 with the draft of
    // settings-view.component.ts:288-295: the loaded source with its text
    // fields trimmed and the two user agents left out when empty.
    let mut draft = source.clone();
    draft["max_streams"] = json!(2);
    draft["stream_user_agent"] = json!("contract-agent");
    draft.as_object_mut().unwrap().remove("user_agent");
    ok(&webview, "update_source", json!({ "source": draft }));
    let updated = find_source(&webview, name);
    assert_eq!(updated["max_streams"], 2);
    assert_eq!(updated["stream_user_agent"], "contract-agent");
    // An emptied number field is NaN, which JSON writes as null.
    draft["max_streams"] = Value::Null;
    ok(&webview, "update_source", json!({ "source": draft }));

    // settings-data.service.ts:37: a custom list has nothing to fetch.
    ok(&webview, "refresh_source", json!({ "source": updated }));
    assert!(find_source(&webview, name)["last_updated"].is_i64());

    // settings-data.service.ts:53
    ok(&webview, "delete_source", json!({ "id": source_id }));
    assert_eq!(
        ok(&webview, "source_name_exists", json!({ "name": name })),
        json!(false)
    );

    // memory.service.ts:21 and :68
    assert!(ok(&webview, "is_container", json!({})).is_boolean());
    assert!(ok(&webview, "get_epg_ids", json!({})).is_array());
    // `get_all_expiries` is not called (it asks the providers); its reply is
    // a map keyed by source id, which JSON carries as string keys. The
    // frontend indexes it with the numeric id, which finds the same key.
    let expiries = serde_json::to_value(HashMap::from([(7_i64, 1_900_000_000_i64)])).unwrap();
    assert_eq!(expiries["7"], 1_900_000_000_i64);
}

#[test]
fn catalog_commands_answer_the_frontend_requests() {
    let _guard = db_test();
    let (_app, webview) = app();
    let name = "contract-catalog";
    let catalog = seed(add_source(&webview, name), name);
    let source_id = catalog.source_id;

    // catalog.service.ts:248-255 as the search page calls it (no scope, no
    // limit: both null).
    let grouped = ok(
        &webview,
        "search_grouped",
        json!({ "request": {
            "query": "joker",
            "source_ids": [source_id],
            "scope": null,
            "limit": null,
            "collapse_variants": true
        }}),
    );
    assert_eq!(grouped["query"], "joker");
    assert!(grouped["index_ready"].is_boolean());
    assert!(grouped.get("corrected_from").is_none());
    let groups = items(&grouped["groups"]);
    assert_eq!(
        groups
            .iter()
            .map(|g| g["media_type"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
    assert_eq!(groups[1]["total"], 1);
    let joker = groups[1]["items"][0].clone();
    assert_item(&joker);
    assert_eq!(joker["title"], "Joker");
    assert_eq!(joker["year"], 2019);
    assert_eq!(joker["variant_count"], 2);
    // Lines name an item's category from its `group_id` (ui/items.ts:172).
    assert_eq!(joker["group_id"], catalog.movies_group);
    assert_item(&grouped["top"]);
    // A matching category carries what the frontend maps
    // (catalog.service.ts:272-277).
    let categories = ok(
        &webview,
        "search_grouped",
        json!({ "request": {
            "query": "action",
            "source_ids": [source_id],
            "scope": null,
            "limit": null,
            "collapse_variants": true
        }}),
    );
    let category = &categories["categories"][0];
    assert_eq!(category["id"], catalog.movies_group);
    assert_eq!(category["name"], "VOD | EN - ACTION");
    assert_eq!(category["media_type"], 1);
    assert_eq!(category["item_count"], 3);
    // A typo: `corrected_from` is the text as typed.
    let corrected = ok(
        &webview,
        "search_grouped",
        json!({ "request": {
            "query": "jokre",
            "source_ids": [source_id],
            "scope": 1,
            "limit": 200,
            "collapse_variants": true
        }}),
    );
    if let Some(from) = corrected.get("corrected_from") {
        assert_eq!(from, "jokre");
        assert_eq!(corrected["query"], "joker");
    }

    // catalog.service.ts:362-374, films, everything, first range with total.
    let films = ok(
        &webview,
        "browse",
        json!({ "request": {
            "source_ids": [source_id],
            "media_types": [1],
            "view": 0,
            "group_id": null,
            "sort": 0,
            "offset": 0,
            "limit": 120,
            "include_total": true,
            "collapse_variants": true
        }}),
    );
    assert_eq!(films["total"], 2);
    assert_eq!(films["offset"], 0);
    items(&films["items"]).iter().for_each(assert_item);
    assert_eq!(films["items"][0]["group_id"], catalog.movies_group);
    // A follow-up range: no total in the reply at all.
    let more = ok(
        &webview,
        "browse",
        json!({ "request": {
            "source_ids": [source_id],
            "media_types": [1],
            "view": 0,
            "group_id": catalog.movies_group,
            "sort": 0,
            "offset": 120,
            "limit": 120,
            "include_total": false,
            "collapse_variants": true
        }}),
    );
    assert!(more.get("total").is_none());
    assert_eq!(items(&more["items"]).len(), 0);
    // The same with the filter fields of catalog.service.ts:80-87 spread in:
    // channels, provider order, only US, only 4K, only events on air.
    let narrowed = ok(
        &webview,
        "browse",
        json!({ "request": {
            "prefixes": ["US"],
            "quality": ["4K"],
            "event_states": ["live"],
            "source_ids": [source_id],
            "media_types": [0],
            "view": 0,
            "group_id": null,
            "sort": 2,
            "offset": 0,
            "limit": 120,
            "include_total": true,
            "collapse_variants": true
        }}),
    );
    assert_eq!(narrowed["total"], 0);
    let on_air = ok(
        &webview,
        "browse",
        json!({ "request": {
            "event_states": ["live"],
            "source_ids": [source_id],
            "media_types": [0],
            "view": 0,
            "group_id": null,
            "sort": 2,
            "offset": 0,
            "limit": 120,
            "include_total": true,
            "collapse_variants": true
        }}),
    );
    assert_eq!(on_air["total"], 1);
    let game = on_air["items"][0].clone();
    assert_item(&game);
    assert_eq!(game["event"]["state"], "live");
    assert_eq!(game["event"]["title"], "HAWKS @ KNICKS");
    assert_eq!(game["variant_count"], 2);

    // catalog.service.ts:390-401: results of a query in one kind.
    let found = ok(
        &webview,
        "browse",
        json!({ "request": {
            "group_id": null,
            "source_ids": [source_id],
            "media_types": [1],
            "query": "joker",
            "offset": 0,
            "limit": 120,
            "include_total": true,
            "collapse_variants": true
        }}),
    );
    assert_eq!(found["total"], 1);
    // catalog.service.ts:427-437: facets, with and without a query.
    for query in [Value::Null, json!("joker")] {
        let page = ok(
            &webview,
            "browse",
            json!({ "request": {
                "source_ids": [source_id],
                "media_types": [1],
                "query": query,
                "offset": 0,
                "limit": 1,
                "include_total": false,
                "collapse_variants": true,
                "include_facets": true
            }}),
        );
        let facets = &page["facets"];
        assert!(facets["has_4k"].is_boolean());
        assert!(facets["prefixes"][0]["prefix"].is_string());
        assert!(facets["categories"][0]["id"].is_i64());
        assert!(facets["categories"][0]["name"].is_string());
    }
    // catalog.service.ts:449: the count of a kind.
    let count = ok(
        &webview,
        "browse",
        json!({ "request": {
            "source_ids": [source_id],
            "media_types": [2],
            "view": 0,
            "group_id": null,
            "sort": 0,
            "offset": 0,
            "limit": 1,
            "include_total": true,
            "collapse_variants": true
        }}),
    );
    assert_eq!(count["total"], 1);
    let series = count["items"][0].clone();
    assert_item(&series);
    assert_eq!(series["url"], catalog.series_url);

    // catalog.service.ts:336-341
    for (media_type, expected) in [(0, 0), (1, 2), (2, 0)] {
        let list = ok(
            &webview,
            "list_categories",
            json!({ "request": {
                "source_ids": [source_id],
                "media_type": media_type,
                "collapse_variants": true
            }}),
        );
        assert_eq!(items(&list).len(), expected, "media type {media_type}");
        for category in items(&list) {
            assert!(category["id"].is_i64());
            assert!(category["name"].is_string());
            // Titles, not rows: the two Jokers count once. A category
            // without titles is listed too, with 0.
            let titles = if category["id"] == catalog.movies_group {
                2
            } else {
                0
            };
            assert_eq!(category["item_count"], titles);
        }
    }

    // catalog.service.ts:291-303 as the home list calls it
    // (home-list.component.ts:113), then as the events page does
    // (browse.ts:253) with a family chosen.
    let events = ok(
        &webview,
        "list_events",
        json!({ "request": {
            "source_ids": [source_id],
            "states": ["live", "upcoming"],
            "upcoming_hours": 12,
            "family": null,
            "prefixes": [],
            "personalise": true,
            "only_preferred": false,
            "offset": 0,
            "limit": 6,
            "collapse_variants": true
        }}),
    );
    assert_eq!(events["total"], 2);
    let listed = items(&events["items"]);
    listed.iter().for_each(assert_item);
    assert_eq!(listed[0]["event"]["state"], "live");
    assert_eq!(listed[1]["event"]["state"], "upcoming");
    assert!(listed[0]["event"]["starts_at"].is_i64());
    let families = items(&events["families"]);
    assert!(!families.is_empty());
    for family in families {
        assert!(family["name"].is_string());
        assert!(family["live"].is_u64() && family["upcoming"].is_u64());
    }
    let family = families[0]["name"].clone();
    let of_family = ok(
        &webview,
        "list_events",
        json!({ "request": {
            "source_ids": [source_id],
            "states": ["live", "upcoming"],
            "upcoming_hours": null,
            "family": family,
            "prefixes": [],
            "personalise": true,
            "only_preferred": false,
            "offset": 120,
            "limit": 120,
            "collapse_variants": true
        }}),
    );
    assert_eq!(of_family["total"], 1);
    assert_eq!(items(&of_family["items"]).len(), 0);
    // The chips keep every family while one is chosen.
    assert_eq!(items(&of_family["families"]).len(), families.len());

    // catalog.service.ts:458-461. The number of versions is what the list
    // promised in `variant_count` (the details panel skips the call when
    // that is 1, item-details.component.ts:131).
    for item in [&joker, &game, &series] {
        let variants = ok(&webview, "get_variants", json!({ "channelId": item["id"] }));
        assert_eq!(variants["channel_id"], item["id"]);
        let versions = items(&variants["variants"]);
        versions.iter().for_each(assert_item);
        assert_eq!(
            versions.len() as u64,
            item["variant_count"].as_u64().unwrap()
        );
    }
    let feeds = ok(&webview, "get_variants", json!({ "channelId": game["id"] }));
    assert!(
        items(&feeds["variants"])
            .iter()
            .any(|feed| feed["event"]["note"] == "KNICKS IN-ARENA")
    );

    // Seasons and episodes: catalog.service.ts:465-482 over the `search`
    // command, with the filters of lines 223-233. `series_id` is the number
    // read from the series' url.
    let series_id: i64 = catalog.series_url.parse().unwrap();
    // The episodes are in the database, so nothing is fetched
    // (catalog.service.ts:488 sends the series item as it came).
    assert_eq!(
        ok(&webview, "get_episodes", json!({ "channel": series })),
        Value::Null
    );
    let seasons = ok(
        &webview,
        "search",
        json!({ "filters": {
            "source_ids": [series["source_id"]],
            "view_type": 0,
            "media_types": [0, 1, 2],
            "page": 1,
            "use_keywords": false,
            "sort": 2,
            "series_id": series_id
        }}),
    );
    let seasons = items(&seasons);
    assert_eq!(seasons.len(), 1);
    assert_channel(&seasons[0]);
    assert_eq!(seasons[0]["media_type"], 4);
    assert_eq!(seasons[0]["name"], "Season 1");
    // A season row has an id and a name and no source of its own; the
    // frontend passes the series for the source (item-details.component.ts:203).
    assert!(seasons[0].get("source_id").is_none());
    let episodes = ok(
        &webview,
        "search",
        json!({ "filters": {
            "source_ids": [series["source_id"]],
            "view_type": 0,
            "media_types": [0, 1, 2],
            "page": 1,
            "use_keywords": false,
            "sort": 2,
            "series_id": series_id,
            "season": seasons[0]["id"]
        }}),
    );
    let episodes = items(&episodes);
    assert_eq!(episodes.len(), 2);
    episodes.iter().for_each(assert_channel);
    assert_eq!(episodes[0]["name"], "S01 E01 - Part 1");
    assert_eq!(episodes[0]["source_id"], source_id);
    assert!(episodes[0]["url"].is_string());

    ok(&webview, "delete_source", json!({ "id": source_id }));
}

#[test]
fn library_commands_change_what_the_lists_return() {
    let _guard = db_test();
    let (_app, webview) = app();
    let name = "contract-library";
    let catalog = seed(add_source(&webview, name), name);
    let source_id = catalog.source_id;
    let browse_films = || {
        ok(
            &webview,
            "browse",
            json!({ "request": {
                "source_ids": [source_id],
                "media_types": [1],
                "view": 0,
                "group_id": null,
                "sort": 0,
                "offset": 0,
                "limit": 120,
                "include_total": true,
                "collapse_variants": true
            }}),
        )
    };
    let films = browse_films();
    let joker = films["items"][0].clone();
    let solo = films["items"][1].clone();
    assert_eq!(joker["title"], "Joker");

    // catalog.service.ts:547-549
    ok(
        &webview,
        "favorite_channel",
        json!({ "channelId": joker["id"] }),
    );
    let favorites = ok(
        &webview,
        "browse",
        json!({ "request": {
            "source_ids": [source_id],
            "media_types": [1],
            "view": 1,
            "group_id": null,
            "sort": 0,
            "offset": 0,
            "limit": 120,
            "include_total": true,
            "collapse_variants": true
        }}),
    );
    assert_eq!(favorites["total"], 1);
    assert_eq!(favorites["items"][0]["favorite"], true);

    // player.service.ts:41, then what `play` itself records when the player
    // closes (not run here).
    ok(&webview, "add_last_watched", json!({ "id": solo["id"] }));
    let event = history::start_event(solo["id"].as_i64());
    history::finish_event(event, 900, false);

    // catalog.service.ts:308. Rows and their fields as models.ts:128-144.
    let rows = ok(&webview, "get_home_rows", json!({}));
    let rows = items(&rows);
    let kinds = ["continue", "favorites", "usual", "most_watched", "category"];
    for row in rows {
        assert!(kinds.contains(&row["kind"].as_str().unwrap()), "{row}");
        assert!(row["title"].is_string());
        items(&row["channels"]).iter().for_each(assert_item);
        if let Some(progress) = row.get("progress") {
            let progress = items(progress);
            assert_eq!(progress.len(), items(&row["channels"]).len());
            for entry in progress {
                let actions = ["resume", "next", "open_series"];
                assert!(actions.contains(&entry["action"].as_str().unwrap()));
                assert!(entry["last_name"].is_string());
                assert!(entry["last_watched"].is_i64());
                assert!(entry["watched_secs"].is_i64());
                for seconds in ["position_secs", "duration_secs"] {
                    // Present, and null when the player reported nothing.
                    let value = entry.get(seconds).unwrap();
                    assert!(value.is_null() || value.is_number());
                }
            }
        }
    }
    let row = |kind: &str| rows.iter().find(|row| row["kind"] == kind);
    let resumed = row("continue").expect("a continue row");
    assert!(
        items(&resumed["channels"])
            .iter()
            .any(|channel| channel["id"] == solo["id"])
    );
    let listed = row("favorites").expect("a favorites row");
    assert!(
        items(&listed["channels"])
            .iter()
            .any(|channel| channel["id"] == joker["id"])
    );

    // library.service.ts:52
    ok(&webview, "remove_from_history", json!({ "id": solo["id"] }));
    let rows = ok(&webview, "get_home_rows", json!({}));
    assert!(
        !items(&rows)
            .iter()
            .filter(|row| row["kind"] == "continue")
            .flat_map(|row| items(&row["channels"]))
            .any(|channel| channel["id"] == solo["id"])
    );
    // settings-data.service.ts:57
    ok(&webview, "clear_history", json!({}));
    ok(
        &webview,
        "unfavorite_channel",
        json!({ "channelId": joker["id"] }),
    );

    // library.service.ts:41, then the Hidden list: catalog.service.ts:507
    // with the filters of lines 223-233.
    ok(
        &webview,
        "hide_channel",
        json!({ "id": solo["id"], "hidden": true }),
    );
    assert_eq!(browse_films()["total"], 1);
    let hidden_request = json!({ "filters": {
        "source_ids": [source_id],
        "view_type": 4,
        "media_types": [0, 1, 2],
        "page": 1,
        "use_keywords": false,
        "sort": 2
    }});
    let hidden = ok(&webview, "search", hidden_request.clone());
    let hidden = items(&hidden);
    assert_eq!(hidden.len(), 1);
    assert_channel(&hidden[0]);
    assert_eq!(hidden[0]["id"], solo["id"]);
    assert_eq!(hidden[0]["hidden"], true);
    assert_eq!(hidden[0]["media_type"], 1);
    // A hidden item's versions can still be asked for
    // (item-details.component.ts:134).
    let versions = ok(&webview, "get_variants", json!({ "channelId": solo["id"] }));
    assert_eq!(items(&versions["variants"]).len(), 1);

    // A category hidden in the classic screens is ALSO in this list, as a
    // row of media type 3 whose id is a category id, not a channel id. The
    // new Hidden list must leave such rows out or unhide them with
    // `hide_group`: `hide_channel` with that id acts on an unrelated channel.
    sql::hide_group(catalog.hidden_group, true).unwrap();
    let hidden = ok(&webview, "search", hidden_request.clone());
    let category = items(&hidden)
        .iter()
        .find(|row| row["media_type"] == 3)
        .expect("the hidden category is listed");
    assert_eq!(category["id"], catalog.hidden_group);
    assert_eq!(category["name"], "VOD | XX - HIDDEN");
    assert!(category["url"].is_null());
    sql::hide_group(catalog.hidden_group, false).unwrap();

    ok(
        &webview,
        "hide_channel",
        json!({ "id": solo["id"], "hidden": false }),
    );
    assert_eq!(items(&ok(&webview, "search", hidden_request)).len(), 0);
    assert_eq!(browse_films()["total"], 2);

    ok(&webview, "delete_source", json!({ "id": source_id }));
}

#[test]
fn sources_are_added_exported_and_restored_from_local_files() {
    let _guard = db_test();
    let (_app, webview) = app();
    let dir = temp_dir("files");

    // "Playlist file": setup-view.component.ts:199-209, catalog.service.ts:522.
    let playlist = dir.join("list.m3u");
    std::fs::write(
        &playlist,
        "#EXTM3U\n\
         #EXTINF:-1 tvg-id=\"one\" group-title=\"News\",Contract One HD\n\
         http://example.invalid/contract/one.ts\n\
         #EXTINF:-1 tvg-id=\"two\" group-title=\"News\",Contract Two HD\n\
         http://example.invalid/contract/two.ts\n",
    )
    .unwrap();
    let file_name = "contract-playlist-file";
    ok(
        &webview,
        "get_m3u8",
        json!({ "source": {
            "name": file_name,
            "enabled": true,
            "source_type": 0,
            "url": playlist.to_string_lossy(),
            "use_tvg_id": false
        }}),
    );
    let file_source = find_source(&webview, file_name);
    assert_eq!(file_source["source_type"], 0);
    let file_source_id = file_source["id"].as_i64().unwrap();
    let channels = ok(
        &webview,
        "browse",
        json!({ "request": {
            "source_ids": [file_source_id],
            "media_types": [0],
            "view": 0,
            "group_id": null,
            "sort": 2,
            "offset": 0,
            "limit": 120,
            "include_total": true,
            "collapse_variants": true
        }}),
    );
    assert_eq!(channels["total"], 2);
    let one = channels["items"][0].clone();
    assert_item(&one);

    // Favourites backup and restore: settings-data.service.ts:76 and :88.
    ok(
        &webview,
        "favorite_channel",
        json!({ "channelId": one["id"] }),
    );
    let backup = dir.join("favs.otvf");
    ok(
        &webview,
        "backup_favs",
        json!({ "id": file_source_id, "path": backup.to_string_lossy() }),
    );
    ok(
        &webview,
        "unfavorite_channel",
        json!({ "channelId": one["id"] }),
    );
    ok(
        &webview,
        "restore_favs",
        json!({ "id": file_source_id, "path": backup.to_string_lossy() }),
    );
    let favorites = ok(
        &webview,
        "browse",
        json!({ "request": {
            "source_ids": [file_source_id],
            "media_types": [0],
            "view": 1,
            "group_id": null,
            "sort": 2,
            "offset": 0,
            "limit": 120,
            "include_total": true,
            "collapse_variants": true
        }}),
    );
    assert_eq!(favorites["total"], 1);

    // Export of a custom list and import of the export:
    // settings-data.service.ts:99, catalog.service.ts:541.
    let custom_name = "contract-custom-export";
    add_source(&webview, custom_name);
    let custom = find_source(&webview, custom_name);
    let export = dir.join("export.otvp");
    ok(
        &webview,
        "share_custom_source",
        json!({ "source": custom, "path": export.to_string_lossy() }),
    );
    let imported_name = "contract-custom-imported";
    ok(
        &webview,
        "import",
        json!({ "path": export.to_string_lossy(), "nameOverride": imported_name }),
    );
    assert_eq!(find_source(&webview, imported_name)["source_type"], 3);
    // With the name field left empty `nameOverride` is undefined, so only
    // `path` is sent (setup-view.component.ts:197). The export's own name is
    // taken already, which is the command's business, not the arguments'.
    if let Err(error) = invoke(
        &webview,
        "import",
        json!({ "path": export.to_string_lossy() }),
    ) {
        assert!(!is_argument_error(&error.to_string()), "{error}");
    }

    for source in [file_name, custom_name, imported_name] {
        let id = find_source(&webview, source)["id"].clone();
        ok(&webview, "delete_source", json!({ "id": id }));
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// `play`, `get_epg`, `get_xtream`, `get_m3u8_from_link` and `cancel_play`
/// would start a player or contact a provider. Each is sent the frontend's
/// payload with one value changed so that the command stops, on its own, at
/// a local check that comes after Tauri has accepted every argument: reaching
/// that check proves the argument names and shapes. The unchanged payloads
/// are checked against the argument types directly.
#[test]
fn commands_that_leave_the_machine_accept_their_arguments() {
    let _guard = db_test();
    let (_app, webview) = app();
    let name = "contract-external";
    let catalog = seed(add_source(&webview, name), name);
    let source_id = catalog.source_id;
    let live = ok(
        &webview,
        "browse",
        json!({ "request": {
            "source_ids": [source_id],
            "media_types": [0],
            "view": 0,
            "group_id": null,
            "sort": 2,
            "offset": 0,
            "limit": 120,
            "include_total": true,
            "collapse_variants": true
        }}),
    );
    let channel = live["items"][0].clone();
    let game = items(&live["items"])
        .iter()
        .find(|item| item.get("event").is_some())
        .unwrap()
        .clone();

    // An item goes back to the backend exactly as it came, parsed fields and
    // event included (activation.service.ts:19, guide-panel.component.ts:110).
    for item in items(&live["items"]) {
        serde_json::from_value::<Channel>(item.clone()).unwrap();
    }
    // The catch-up channels the guide builds (guide-panel.component.ts:145-152
    // and :158-165).
    let catch_up = json!({
        "id": -1,
        "url": "http://example.invalid/timeshift/1.ts",
        "name": "Evening News",
        "media_type": 1,
        "favorite": false,
        "source_id": source_id
    });
    let parsed = serde_json::from_value::<Channel>(catch_up.clone()).unwrap();
    assert_eq!(parsed.id, Some(-1));

    // player.service.ts:44-48: play, record to the default folder, record to
    // a chosen file. Without an address the command stops before the player.
    let mut unplayable = game.clone();
    unplayable["url"] = Value::Null;
    for (record, record_path) in [
        (false, None),
        (true, None),
        (true, Some(json!("/tmp/contract/recording.mp4"))),
    ] {
        let payload = without_undefined(
            json!({ "channel": unplayable, "record": record }),
            &[("recordPath", record_path)],
        );
        let error = body_error(&webview, "play", payload);
        assert!(error.contains("no channel url"), "{error}");
    }
    let mut unplayable = catch_up.clone();
    unplayable["url"] = Value::Null;
    let error = body_error(
        &webview,
        "play",
        json!({ "channel": unplayable, "record": false }),
    );
    assert!(error.contains("no channel url"), "{error}");

    // player.service.ts:80-83. Nothing is playing: the command says so. A
    // catch-up programme is stopped under the id -1.
    for channel_id in [channel["id"].clone(), json!(-1)] {
        let error = body_error(
            &webview,
            "cancel_play",
            json!({ "sourceId": source_id, "channelId": channel_id }),
        );
        assert!(
            error.contains("no indexMap") || error.contains("no channel found"),
            "{error}"
        );
    }
    // downloads.service.ts:70: the same for a download that is not running.
    for download_id in [
        channel["id"].to_string(),
        format!("{}-98765", channel["id"]),
    ] {
        let error = body_error(
            &webview,
            "abort_download",
            json!({ "sourceId": source_id, "downloadId": download_id }),
        );
        assert!(
            error.contains("no indexMap") || error.contains("no channel found"),
            "{error}"
        );
    }

    // guide-panel.component.ts:110. The item is sent whole; this source is a
    // custom list without a server, so the command stops before any request.
    body_error(&webview, "get_epg", json!({ "channel": channel }));
    body_error(&webview, "get_epg", json!({ "channel": game }));

    // "Xtream login" and "Playlist link": setup-view.component.ts:199-226,
    // catalog.service.ts:525 and :528. The address is replaced by text that
    // is not one, so no request can be made.
    let xtream = json!({
        "name": "contract-xtream",
        "enabled": true,
        "source_type": 2,
        "url": "http://provider.invalid/player_api.php",
        "username": "user",
        "password": "secret",
        "user_agent": "contract-agent"
    });
    let link = json!({
        "name": "contract-link",
        "enabled": true,
        "source_type": 1,
        "url": "http://provider.invalid/list.m3u",
        "use_tvg_id": true
    });
    for (command, mut source) in [("get_xtream", xtream), ("get_m3u8_from_link", link)] {
        serde_json::from_value::<Source>(source.clone()).unwrap();
        source["url"] = json!("not an address");
        body_error(&webview, command, json!({ "source": source }));
        assert_eq!(
            ok(
                &webview,
                "source_name_exists",
                json!({ "name": source["name"] })
            ),
            json!(false)
        );
    }

    ok(&webview, "delete_source", json!({ "id": source_id }));
}

/// A server on this machine that answers one request with `body`.
fn serve_once(body: Vec<u8>) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0_u8; 2048];
        let _ = stream.read(&mut request);
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(head.as_bytes());
        let _ = stream.write_all(&body);
    });
    format!("http://{address}/film.mp4")
}

/// `download` is run for real against a server on this machine: the
/// arguments of downloads.service.ts:55, the file it writes, and the
/// `progress-<id>` event the frontend listens for (downloads.service.ts:54).
#[test]
fn download_reports_progress_under_the_id_the_frontend_listens_for() {
    let _guard = db_test();
    let (app, webview) = app();
    let name = "contract-download";
    let catalog = seed(add_source(&webview, name), name);
    let source_id = catalog.source_id;
    let films = ok(
        &webview,
        "browse",
        json!({ "request": {
            "source_ids": [source_id],
            "media_types": [1],
            "view": 0,
            "group_id": null,
            "sort": 0,
            "offset": 0,
            "limit": 120,
            "include_total": true,
            "collapse_variants": true
        }}),
    );
    let dir = temp_dir("download");
    let body = vec![7_u8; 64 * 1024];

    // A film from its menu (item-actions.service.ts:72-76): the id is the
    // film's own, as text. A catch-up programme (guide-panel.component.ts:138
    // and :158-165): channel id, a dash, the programme id.
    let mut film = films["items"][0].clone();
    let film_id = film["id"].to_string();
    film["url"] = json!(serve_once(body.clone()));
    let catch_up = json!({
        "id": film["id"],
        "url": serve_once(body.clone()),
        "name": "Evening News",
        "media_type": 1,
        "favorite": false,
        "source_id": source_id
    });
    let catch_up_id = format!("{film_id}-98765");

    for (download_id, channel) in [(film_id, film), (catch_up_id, catch_up)] {
        let seen = Arc::new(StdMutex::new(Vec::<String>::new()));
        let sink = seen.clone();
        // What `listen("progress-" + id)` subscribes to.
        let listener = app.listen_any(format!("progress-{download_id}"), move |event| {
            sink.lock().unwrap().push(event.payload().to_string());
        });
        let path = dir.join(format!("{download_id}.mp4"));
        assert_eq!(
            ok(
                &webview,
                "download",
                json!({
                    "downloadId": download_id,
                    "channel": channel,
                    "path": path.to_string_lossy()
                }),
            ),
            Value::Null
        );
        app.unlisten(listener);
        assert_eq!(std::fs::read(&path).unwrap(), body);
        let seen = seen.lock().unwrap();
        assert!(!seen.is_empty(), "no progress event for {download_id}");
        // The payload is a bare number from 0 to 100 (it may have decimals;
        // the frontend rounds it, downloads.service.ts:78).
        let progress: Vec<f64> = seen
            .iter()
            .map(|payload| serde_json::from_str(payload).unwrap())
            .collect();
        assert!(progress.iter().all(|value| (0.0..=100.0).contains(value)));
        assert_eq!(progress.last(), Some(&100.0));
    }

    // Without `path` (undefined unless the user is asked where to save) the
    // argument is simply absent; an unknown source stops the command before
    // any request.
    let mut orphan = films["items"][0].clone();
    orphan["source_id"] = json!(-424242);
    let error = body_error(
        &webview,
        "download",
        json!({ "downloadId": "1", "channel": orphan }),
    );
    assert!(error.contains("failed to fetch source"), "{error}");

    ok(&webview, "delete_source", json!({ "id": source_id }));
    let _ = std::fs::remove_dir_all(dir);
}

/// The family the frontend derives from a slot to follow it
/// (item-actions.service.ts:98): `slot.replace(/\s*\d+\s*$/, "").trim()`.
fn frontend_family(slot: &str) -> String {
    static TRAILING_NUMBER: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"\s*\d+\s*$").unwrap());
    TRAILING_NUMBER.replace(slot, "").trim().to_string()
}

fn events_request(source_ids: &[i64], family: Value, personalise: bool, limit: u32) -> Value {
    // catalog.service.ts:291-303
    json!({ "request": {
        "source_ids": source_ids,
        "states": ["live", "upcoming"],
        "upcoming_hours": null,
        "family": family,
        "prefixes": [],
        "personalise": personalise,
        "only_preferred": false,
        "offset": 0,
        "limit": limit,
        "collapse_variants": true
    }})
}

/// Removes the stored live preferences when a test ends, pass or fail.
struct NoLivePreferences;
impl Drop for NoLivePreferences {
    fn drop(&mut self) {
        let _ = live_prefs::set_live_preferences(Default::default());
    }
}

/// The personal-Live calls of live-prefs.service.ts, and the round trip of
/// a family name: read from a slot by the frontend, stored, sent back as a
/// filter, and returned as the reason an event was moved up.
#[test]
fn live_preferences_and_families_round_trip() {
    let _guard = db_test();
    let _reset = NoLivePreferences;
    let (_app, webview) = app();
    let name = "contract-personal";
    let source_id = add_source(&webview, name);
    let now = chrono::Utc::now().timestamp();
    let on_air = written(now - 20 * 60);
    let names = [
        format!("US - NBA GAME 09 : HAWKS @ KNICKS {on_air}"),
        format!("US - ESPN+ 471 : WARRIORS @ KINGS {on_air}"),
        format!("UK - DAZN PPV 21 : SMITH VS PRICE {on_air}"),
        format!("US - UFC 03 : BFL 89 – {on_air}"),
        "US - ESPN HD".to_string(),
        "UK - BBC ONE FHD".to_string(),
    ];
    sql::do_tx(|tx| {
        for (i, channel) in names.iter().enumerate() {
            let url = format!("http://example.invalid/{name}/{i}.ts");
            sql::insert_channel(tx, test_channel(channel, &url, source_id, 0))?;
        }
        sql::analyze(tx)
    })
    .unwrap();

    // live-prefs.service.ts:106: three lists, always present.
    let none = json!({ "preferred_prefixes": [], "followed_families": [], "followed_teams": [] });
    assert_eq!(ok(&webview, "get_live_preferences", json!({})), none);

    // live-prefs.service.ts:168-169 with the system locale, and with none.
    for country in [json!("en-US"), Value::Null] {
        let suggestions = ok(
            &webview,
            "suggest_live_preferences",
            json!({ "request": { "source_ids": [source_id], "country": country } }),
        );
        assert!(suggestions["country_prefixes"].is_array());
        for prefix in items(&suggestions["prefixes"]) {
            assert!(prefix["prefix"].is_string());
            assert!(prefix["channels"].is_u64() && prefix["events"].is_u64());
        }
        assert!(!items(&suggestions["families"]).is_empty());
        for family in items(&suggestions["families"]) {
            assert!(family["name"].is_string());
            assert!(family["events"].is_u64());
            assert!(family["live"].is_u64() && family["upcoming"].is_u64());
        }
        for list in ["prefixes", "families", "teams"] {
            assert!(suggestions["learned"][list].is_array());
        }
        assert_eq!(suggestions["preferences"], none);
    }

    // live-prefs.service.ts:172-179: the country picker (filters.component.ts:216),
    // the welcome page (welcome.component.ts:182) and a team lookup (line 146).
    // `prefixes` is undefined, so absent, unless countries are chosen.
    for request in [
        json!({ "source_ids": [source_id], "team_query": null, "limit": 200 }),
        json!({ "source_ids": [source_id], "prefixes": ["US"], "team_query": null, "limit": 200 }),
        json!({ "source_ids": [source_id], "team_query": "KNICKS", "limit": 50 }),
    ] {
        let followable = ok(&webview, "list_followable", json!({ "request": request }));
        for prefix in items(&followable["prefixes"]) {
            assert!(prefix["prefix"].is_string());
        }
        for family in items(&followable["families"]) {
            assert!(family["name"].is_string() && family["events"].is_u64());
        }
        for team in items(&followable["teams"]) {
            assert!(team["name"].is_string());
            assert!(team["upcoming"].is_u64() && team["channels"].is_u64());
        }
    }
    let teams = ok(
        &webview,
        "list_followable",
        json!({ "request": { "source_ids": [source_id], "team_query": "KNICKS", "limit": 50 } }),
    );
    assert!(
        items(&teams["teams"])
            .iter()
            .any(|team| team["name"] == "KNICKS")
    );

    // Every event: the family the frontend reads from its slot is the family
    // the backend lists, filters by, stores and gives back as the reason.
    let all = ok(
        &webview,
        "list_events",
        events_request(&[source_id], Value::Null, true, 120),
    );
    assert_eq!(all["total"], 4);
    let listed: Vec<String> = items(&all["families"])
        .iter()
        .map(|family| family["name"].as_str().unwrap().to_string())
        .collect();
    for item in items(&all["items"]) {
        assert_item(item);
        let slot = item["event"]["slot"].as_str().unwrap();
        let family = frontend_family(slot);
        assert!(listed.contains(&family), "{family:?} not in {listed:?}");
        let of_family = ok(
            &webview,
            "list_events",
            events_request(&[source_id], json!(family), true, 120),
        );
        assert_eq!(of_family["total"], 1, "{family}");
        assert_eq!(of_family["items"][0]["id"], item["id"]);

        // live-prefs.service.ts:120 with the object of lines 131-135.
        let stored = ok(
            &webview,
            "set_live_preferences",
            json!({ "preferences": {
                "preferred_prefixes": [],
                "followed_families": [family],
                "followed_teams": []
            }}),
        );
        // `followsFamily` compares with `includes`: the text must come back unchanged.
        assert_eq!(stored["followed_families"], json!([family]));
        assert_eq!(ok(&webview, "get_live_preferences", json!({})), stored);
        let personal = ok(
            &webview,
            "list_events",
            events_request(&[source_id], Value::Null, true, 120),
        );
        let first = &personal["items"][0];
        assert_eq!(first["id"], item["id"], "{family}");
        assert_eq!(first["reason"], "family");
        assert_eq!(first["reason_name"], json!(family));
        // Switched off (home-list.component.ts:129, browse.ts:411): no reasons.
        let plain = ok(
            &webview,
            "list_events",
            events_request(&[source_id], Value::Null, false, 120),
        );
        assert!(
            items(&plain["items"])
                .iter()
                .all(|item| item.get("reason").is_none())
        );
    }

    // The welcome page saves all three lists at once (welcome.component.ts:239).
    let stored = ok(
        &webview,
        "set_live_preferences",
        json!({ "preferences": {
            "preferred_prefixes": ["UK"],
            "followed_families": ["NBA GAME"],
            "followed_teams": ["KNICKS"]
        }}),
    );
    assert_eq!(stored["preferred_prefixes"], json!(["UK"]));
    let personal = ok(
        &webview,
        "list_events",
        events_request(&[source_id], Value::Null, true, 120),
    );
    let reasons: Vec<(&str, &str)> = items(&personal["items"])
        .iter()
        .filter_map(|item| Some((item.get("reason")?.as_str()?, item["reason_name"].as_str()?)))
        .collect();
    assert!(reasons.contains(&("team", "KNICKS")), "{reasons:?}");
    assert!(reasons.contains(&("country", "UK")), "{reasons:?}");
    // Only the user's countries: a request the interface can make
    // (catalog.service.ts:298).
    let mut only = events_request(&[source_id], Value::Null, true, 120);
    only["request"]["only_preferred"] = json!(true);
    let only = ok(&webview, "list_events", only);
    assert_eq!(only["total"], 1);
    assert_eq!(only["items"][0]["prefix"], "UK");

    ok(&webview, "delete_source", json!({ "id": source_id }));
}

/// Calls reported by the feature branches that are still in progress, in
/// the shapes they said they send.
#[test]
fn calls_reported_by_the_feature_branches_are_accepted() {
    let _guard = db_test();
    let (_app, webview) = app();
    let name = "contract-reported";
    let catalog = seed(add_source(&webview, name), name);
    let source_id = catalog.source_id;

    // The history list: every kind, view 3, nothing else.
    let film = ok(
        &webview,
        "browse",
        json!({ "request": { "source_ids": [source_id], "media_types": [1], "limit": 1 } }),
    )["items"][0]
        .clone();
    ok(&webview, "add_last_watched", json!({ "id": film["id"] }));
    let history_request = json!({ "request": {
        "source_ids": [source_id],
        "media_types": [0, 1, 2],
        "view": 3,
        "offset": 0,
        "limit": 120,
        "include_total": true
    }});
    let history = ok(&webview, "browse", history_request.clone());
    assert_eq!(history["total"], 1);
    assert_item(&history["items"][0]);
    assert_eq!(history["items"][0]["id"], film["id"]);
    ok(&webview, "remove_from_history", json!({ "id": film["id"] }));
    assert_eq!(ok(&webview, "browse", history_request.clone())["total"], 0);
    ok(&webview, "add_last_watched", json!({ "id": film["id"] }));
    ok(&webview, "clear_history", json!({}));
    assert_eq!(ok(&webview, "browse", history_request)["total"], 0);

    // Hidden categories: listed by `search`, unhidden with `hide_group`.
    let hidden_request = json!({ "filters": {
        "source_ids": [source_id],
        "view_type": 4,
        "media_types": [0, 1, 2],
        "page": 1,
        "use_keywords": false,
        "sort": 2
    }});
    ok(
        &webview,
        "hide_group",
        json!({ "id": catalog.hidden_group, "hidden": true }),
    );
    let hidden = ok(&webview, "search", hidden_request.clone());
    assert_eq!(items(&hidden).len(), 1);
    assert_eq!(hidden[0]["media_type"], 3);
    assert_eq!(hidden[0]["id"], catalog.hidden_group);
    ok(
        &webview,
        "hide_group",
        json!({ "id": catalog.hidden_group, "hidden": false }),
    );
    assert_eq!(items(&ok(&webview, "search", hidden_request)).len(), 0);

    assert!(ok(&webview, "get_epg_ids", json!({})).is_array());
    // `add_epg` and `remove_epg` take the real app handle (they start the
    // notification thread), so they cannot be registered here. Their
    // arguments are `epg: EPGNotify` and `epg_id: String` (`epgId` on the
    // wire, like `channelId` above); the object is checked against the type.
    let notify: EPGNotify = serde_json::from_value(json!({
        "epg_id": "98765",
        "title": "Evening News",
        "start_timestamp": 1_796_005_200_i64,
        "channel_name": "US - ESPN HD"
    }))
    .unwrap();
    assert_eq!(notify.epg_id, "98765");

    ok(&webview, "delete_source", json!({ "id": source_id }));
}

fn custom_categories(webview: &Webview, source_id: i64) -> Vec<Value> {
    // custom-lists.service.ts:92-100
    items(&ok(
        webview,
        "search",
        json!({ "filters": {
            "source_ids": [source_id],
            "media_types": [0, 1, 2],
            "view_type": 2,
            "page": 1,
            "use_keywords": false,
            "sort": 2
        }}),
    ))
    .clone()
}

fn custom_channels(webview: &Webview, source_id: i64) -> Vec<Value> {
    items(
        &ok(
            webview,
            "browse",
            json!({ "request": {
                "source_ids": [source_id],
                "media_types": [0],
                "view": 0,
                "group_id": null,
                "sort": 2,
                "offset": 0,
                "limit": 120,
                "include_total": true,
                "collapse_variants": true
            }}),
        )["items"],
    )
    .clone()
}

/// Custom channels and categories as `src/app/ft/custom` (branch
/// perf/quiet-custom) adds, edits, shares, imports and deletes them.
#[test]
fn custom_lists_are_edited_in_the_frontend_shapes() {
    let _guard = db_test();
    let (_app, webview) = app();
    let dir = temp_dir("custom");
    let name = "contract-custom";
    let source_id = add_source(&webview, name);

    // Categories: validation.ts:74-76 (`id` and an empty `image` are
    // undefined, so absent), custom-lists.service.ts:108-116.
    assert_eq!(
        ok(
            &webview,
            "group_exists",
            json!({ "name": "Sports", "sourceId": source_id })
        ),
        json!(false)
    );
    ok(
        &webview,
        "add_custom_group",
        json!({ "group": { "name": "Sports", "source_id": source_id } }),
    );
    ok(
        &webview,
        "add_custom_group",
        json!({ "group": {
            "name": "News",
            "image": "http://example.invalid/news.png",
            "source_id": source_id
        }}),
    );
    assert_eq!(
        ok(
            &webview,
            "group_exists",
            json!({ "name": "Sports", "sourceId": source_id })
        ),
        json!(true)
    );
    // custom-lists.service.ts:44: the picker of the channel form reads id and name.
    let picker = ok(
        &webview,
        "group_auto_complete",
        json!({ "query": "", "sourceId": source_id }),
    );
    assert_eq!(items(&picker).len(), 2);
    for group in items(&picker) {
        assert!(group["id"].is_i64() && group["name"].is_string());
    }
    // The categories panel reads id, name and image of these rows, and sends
    // a row back whole to share it (categories-panel.component.ts).
    let categories = custom_categories(&webview, source_id);
    assert_eq!(categories.len(), 2);
    for category in &categories {
        assert_channel(category);
        assert_eq!(category["media_type"], 3);
        assert_eq!(category["source_id"], source_id);
    }
    let sports = categories
        .iter()
        .find(|c| c["name"] == "Sports")
        .unwrap()
        .clone();
    let news = categories
        .iter()
        .find(|c| c["name"] == "News")
        .unwrap()
        .clone();
    assert!(sports["image"].is_null());
    assert_eq!(news["image"], "http://example.invalid/news.png");
    ok(
        &webview,
        "edit_custom_group",
        json!({ "group": { "id": news["id"], "name": "World news", "source_id": source_id } }),
    );
    let renamed = custom_categories(&webview, source_id);
    let world = renamed
        .iter()
        .find(|c| c["id"] == news["id"])
        .unwrap()
        .clone();
    assert_eq!(world["name"], "World news");
    // The image was left out of the payload: it is removed.
    assert!(world["image"].is_null());

    // Channels: validation.ts:50-70. Without headers the key is absent; with
    // them, only the filled ones are present.
    assert_eq!(
        ok(
            &webview,
            "channel_exists",
            json!({ "name": "One", "url": "http://example.invalid/one.m3u8", "sourceId": source_id }),
        ),
        json!(false)
    );
    ok(
        &webview,
        "add_custom_channel",
        json!({ "channel": { "data": {
            "name": "One",
            "url": "http://example.invalid/one.m3u8",
            "media_type": 0,
            "source_id": source_id,
            "favorite": false
        }}}),
    );
    ok(
        &webview,
        "add_custom_channel",
        json!({ "channel": {
            "data": {
                "name": "Two",
                "url": "http://example.invalid/two.m3u8",
                "image": "http://example.invalid/two.png",
                "media_type": 0,
                "source_id": source_id,
                "group_id": sports["id"],
                "favorite": false
            },
            "headers": { "user_agent": "contract-agent", "ignore_ssl": true }
        }}),
    );
    assert_eq!(
        ok(
            &webview,
            "channel_exists",
            json!({ "name": "One", "url": "http://example.invalid/one.m3u8", "sourceId": source_id }),
        ),
        json!(true)
    );
    let channels = custom_channels(&webview, source_id);
    assert_eq!(channels.len(), 2);
    let one = channels
        .iter()
        .find(|c| c["name"] == "One")
        .unwrap()
        .clone();
    let two = channels
        .iter()
        .find(|c| c["name"] == "Two")
        .unwrap()
        .clone();
    assert_eq!(two["group_id"], sports["id"]);
    assert_eq!(two["image"], "http://example.invalid/two.png");

    // custom-lists.service.ts:54 with the listed item's id and group_id; what
    // channel-form.component.ts:187-199 reads of the reply.
    let extra = ok(
        &webview,
        "get_custom_channel_extra_data",
        json!({ "id": two["id"], "groupId": two["group_id"] }),
    );
    assert_eq!(extra["headers"]["user_agent"], "contract-agent");
    assert_eq!(extra["headers"]["ignore_ssl"], true);
    assert!(extra["headers"]["referrer"].is_null());
    assert!(extra["headers"]["http_origin"].is_null());
    assert_eq!(extra["group"]["id"], sports["id"]);
    assert_eq!(extra["group"]["name"], "Sports");
    // A channel without category or headers: `groupId` is absent (undefined)
    // or null, and both parts of the reply are null.
    for payload in [
        json!({ "id": one["id"] }),
        json!({ "id": one["id"], "groupId": null }),
    ] {
        let extra = ok(&webview, "get_custom_channel_extra_data", payload);
        assert!(extra["headers"].is_null() && extra["group"].is_null());
    }

    // An edit that empties the headers leaves the key out: they are removed.
    ok(
        &webview,
        "edit_custom_channel",
        json!({ "channel": { "data": {
            "id": two["id"],
            "name": "Two HD",
            "url": "http://example.invalid/two.m3u8",
            "media_type": 0,
            "source_id": source_id,
            "group_id": world["id"],
            "favorite": false
        }}}),
    );
    let extra = ok(
        &webview,
        "get_custom_channel_extra_data",
        json!({ "id": two["id"], "groupId": world["id"] }),
    );
    assert!(extra["headers"].is_null());
    assert_eq!(extra["group"]["name"], "World news");
    // And one that sets them.
    ok(
        &webview,
        "edit_custom_channel",
        json!({ "channel": {
            "data": {
                "id": one["id"],
                "name": "One",
                "url": "http://example.invalid/one.m3u8",
                "media_type": 0,
                "source_id": source_id,
                "group_id": world["id"],
                "favorite": false
            },
            "headers": { "referrer": "http://example.invalid/" }
        }}),
    );
    let extra = ok(
        &webview,
        "get_custom_channel_extra_data",
        json!({ "id": one["id"], "groupId": world["id"] }),
    );
    assert_eq!(extra["headers"]["referrer"], "http://example.invalid/");
    let channels = custom_channels(&webview, source_id);
    let one = channels
        .iter()
        .find(|c| c["id"] == one["id"])
        .unwrap()
        .clone();
    let two = channels
        .iter()
        .find(|c| c["id"] == two["id"])
        .unwrap()
        .clone();
    assert_eq!(two["name"], "Two HD");
    assert!(two["image"].is_null());

    // Sharing: the listed item and the category row go back whole
    // (custom-lists.service.ts:78 and :141).
    let channel_file = dir.join("one.otv");
    ok(
        &webview,
        "share_custom_channel",
        json!({ "channel": one, "path": channel_file.to_string_lossy() }),
    );
    let group_file = dir.join("world.otvg");
    ok(
        &webview,
        "share_custom_group",
        json!({ "group": world, "path": group_file.to_string_lossy() }),
    );
    // Importing into another list: custom-lists.service.ts:164, with a name
    // and (the field left empty: undefined) without.
    let other = add_source(&webview, "contract-custom-other");
    ok(
        &webview,
        "import",
        json!({ "sourceId": other, "path": channel_file.to_string_lossy(), "nameOverride": "One again" }),
    );
    ok(
        &webview,
        "import",
        json!({ "sourceId": other, "path": group_file.to_string_lossy() }),
    );
    let imported = custom_channels(&webview, other);
    let names: Vec<&str> = imported
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"One again"), "{names:?}");
    assert!(names.contains(&"Two HD"), "{names:?}");
    let imported_groups = custom_categories(&webview, other);
    assert_eq!(imported_groups.len(), 1);
    assert_eq!(imported_groups[0]["name"], "World news");
    // The shared channel kept its headers.
    let again = imported.iter().find(|c| c["name"] == "One again").unwrap();
    let extra = ok(
        &webview,
        "get_custom_channel_extra_data",
        json!({ "id": again["id"] }),
    );
    assert_eq!(extra["headers"]["referrer"], "http://example.invalid/");
    // A channel shared from another computer names a category of THAT
    // computer's database; it arrives without a category.
    let mut foreign: Value =
        serde_json::from_str(&std::fs::read_to_string(&channel_file).unwrap()).unwrap();
    assert_eq!(foreign["data"]["group_id"], world["id"]);
    foreign["data"]["group_id"] = json!(987_654_321);
    let foreign_file = dir.join("foreign.otv");
    std::fs::write(&foreign_file, foreign.to_string()).unwrap();
    ok(
        &webview,
        "import",
        json!({ "sourceId": other, "path": foreign_file.to_string_lossy(), "nameOverride": "From elsewhere" }),
    );
    let elsewhere = custom_channels(&webview, other)
        .into_iter()
        .find(|c| c["name"] == "From elsewhere")
        .unwrap();
    assert!(elsewhere["group_id"].is_null());
    // The same file twice is refused by the command, not by its arguments.
    let error = body_error(
        &webview,
        "import",
        json!({ "sourceId": other, "path": group_file.to_string_lossy() }),
    );
    assert!(error.contains("Duplicate exists"), "{error}");

    // Deleting categories: custom-lists.service.ts:125-129. Not empty and
    // moved to another; not empty and moved to none (`newId` undefined);
    // empty.
    assert_eq!(
        ok(&webview, "group_not_empty", json!({ "id": world["id"] })),
        json!(true)
    );
    assert_eq!(
        ok(&webview, "group_not_empty", json!({ "id": sports["id"] })),
        json!(false)
    );
    ok(
        &webview,
        "delete_custom_group",
        json!({ "id": world["id"], "newId": sports["id"], "doChannelsUpdate": true }),
    );
    let channels = custom_channels(&webview, source_id);
    assert!(channels.iter().all(|c| c["group_id"] == sports["id"]));
    ok(
        &webview,
        "delete_custom_group",
        json!({ "id": sports["id"], "doChannelsUpdate": true }),
    );
    let channels = custom_channels(&webview, source_id);
    assert_eq!(channels.len(), 2);
    assert!(channels.iter().all(|c| c["group_id"].is_null()));
    // `doChannelsUpdate: false` is only sent for a category `group_not_empty`
    // called empty; one that still has channels is refused by the database.
    let error = body_error(
        &webview,
        "delete_custom_group",
        json!({ "id": imported_groups[0]["id"], "doChannelsUpdate": false }),
    );
    assert!(error.contains("FOREIGN KEY"), "{error}");
    ok(
        &webview,
        "add_custom_group",
        json!({ "group": { "name": "Empty", "source_id": source_id } }),
    );
    let empty = custom_categories(&webview, source_id)[0].clone();
    assert_eq!(
        ok(&webview, "group_not_empty", json!({ "id": empty["id"] })),
        json!(false)
    );
    ok(
        &webview,
        "delete_custom_group",
        json!({ "id": empty["id"], "doChannelsUpdate": false }),
    );
    assert_eq!(custom_categories(&webview, source_id).len(), 0);

    // custom-lists.service.ts:66
    ok(
        &webview,
        "delete_custom_channel",
        json!({ "id": one["id"] }),
    );
    assert_eq!(custom_channels(&webview, source_id).len(), 1);

    for id in [source_id, other] {
        ok(&webview, "delete_source", json!({ "id": id }));
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// The re-stream calls of both feature branches (`src/app/ft/custom` and
/// `src/app/ft/more`). `start_restream` (ffmpeg and a web server),
/// `watch_self` (the player) and `get_network_info` (asks an outside service
/// for the public address) are not run; their shapes are checked against the
/// types.
#[test]
fn restream_calls_and_replies_have_the_shapes_the_frontend_uses() {
    let _guard = db_test();
    let (_app, webview) = app();
    let dir = temp_dir("restream");
    let name = "contract-restream";
    let catalog = seed(add_source(&webview, name), name);
    let channel = custom_channels(&webview, catalog.source_id)[0].clone();

    // `start_restream { channel, port }`: the listed item and the port that
    // `get_network_info` gave.
    serde_json::from_value::<Channel>(channel.clone()).unwrap();
    // `get_network_info`: the addresses are WHOLE (`http://ip:port/stream.m3u8`),
    // `wan_ip` is one string, not a list (`models/networkInfo.ts` says a list).
    let network = serde_json::to_value(NetworkInfo {
        port: 3000,
        local_ips: vec!["http://192.168.1.20:3000/stream.m3u8".to_string()],
        wan_ip: "http://203.0.113.5:3000/stream.m3u8".to_string(),
    })
    .unwrap();
    assert!(network["port"].is_u64());
    assert!(network["local_ips"][0].is_string());
    assert!(network["wan_ip"].is_string());
    serde_json::from_value::<u16>(network["port"].clone()).unwrap();

    // Nothing is running: stopping is accepted and does nothing. Sent with
    // an empty object (custom) and with no arguments (more).
    assert_eq!(ok(&webview, "stop_restream", json!({})), Value::Null);

    // `share_restream { address, channel, path }` writes a channel another
    // Fred TV imports into a custom list.
    let file = dir.join("espn_rst.otv");
    let address = network["local_ips"][0].clone();
    ok(
        &webview,
        "share_restream",
        json!({ "address": address, "channel": channel, "path": file.to_string_lossy() }),
    );
    let other = add_source(&webview, "contract-restream-other");
    ok(
        &webview,
        "import",
        json!({ "sourceId": other, "path": file.to_string_lossy() }),
    );
    let imported = custom_channels(&webview, other);
    assert_eq!(imported.len(), 1);
    assert_eq!(
        imported[0]["name"],
        json!(format!("RST | {}", channel["name"].as_str().unwrap()))
    );
    assert_eq!(imported[0]["url"], address);

    for id in [catalog.source_id, other] {
        ok(&webview, "delete_source", json!({ "id": id }));
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Whole-list actions (`src/app/ft/more/bulk.ts:31-41`,
/// more-data.service.ts:87-89) and the title-sorted film list with its
/// letter offsets (catalog.service.ts:375-394).
#[test]
fn bulk_actions_and_title_lists_match_the_frontend_requests() {
    let _guard = db_test();
    let (_app, webview) = app();
    let name = "contract-bulk";
    let catalog = seed(add_source(&webview, name), name);
    let source_id = catalog.source_id;
    let films = |view: u8, first: bool| {
        let mut request = json!({
            "source_ids": [source_id],
            "media_types": [1],
            "view": view,
            "group_id": null,
            "sort": 3,
            "offset": 0,
            "limit": 120,
            "include_total": first,
            "collapse_variants": true
        });
        if first {
            request["include_letter_offsets"] = json!(true);
        }
        ok(&webview, "browse", json!({ "request": request }))
    };
    // By title: "Joker" before "Solo Film", whatever their prefixes; each
    // initial once, with the row it starts at.
    let listed = films(0, true);
    assert_eq!(listed["total"], 2);
    assert_eq!(listed["items"][0]["title"], "Joker");
    assert_eq!(listed["items"][1]["title"], "Solo Film");
    assert_eq!(
        listed["letter_offsets"],
        json!([{ "letter": "J", "offset": 0 }, { "letter": "S", "offset": 1 }])
    );
    // Later pages do not ask for them and do not get them.
    assert!(films(0, false).get("letter_offsets").is_none());

    // A category: `group_id` present; favourites: view 1 and no `group_id`.
    let of_category = |action: u8| {
        json!({
            "filters": {
                "source_ids": [source_id],
                "media_types": [1],
                "view_type": 0,
                "page": 1,
                "group_id": catalog.movies_group,
                "use_keywords": false,
                "sort": 2
            },
            "action": action
        })
    };
    assert_eq!(ok(&webview, "bulk_update", of_category(2)), Value::Null);
    // Every version of each title: 3 rows, 2 titles.
    let favorites = films(1, true);
    assert_eq!(favorites["total"], 3);
    ok(
        &webview,
        "bulk_update",
        json!({
            "filters": {
                "source_ids": [source_id],
                "media_types": [1],
                "view_type": 1,
                "page": 1,
                "use_keywords": false,
                "sort": 2
            },
            "action": 3
        }),
    );
    assert_eq!(films(1, true)["total"], 0);
    ok(&webview, "bulk_update", of_category(0));
    assert_eq!(films(0, true)["total"], 0);
    // An action the backend does not know is refused in the command.
    body_error(&webview, "bulk_update", of_category(9));

    ok(&webview, "delete_source", json!({ "id": source_id }));
}

/// Replaces everything in a reply that could carry a provider address:
/// stream URLs hold the account's credentials, and images may be served by
/// the provider. A series keeps its url, which is only its numeric id.
fn without_addresses(value: &mut Value) {
    match value {
        Value::Object(object) => {
            for (key, entry) in object.iter_mut() {
                match (key.as_str(), &entry) {
                    ("url", Value::String(url)) if url.parse::<u64>().is_err() => {
                        *entry = json!("http://example.invalid/stream");
                    }
                    ("image", Value::String(_)) => {
                        *entry = json!("https://example.invalid/image.png");
                    }
                    _ => without_addresses(entry),
                }
            }
        }
        Value::Array(list) => list.iter_mut().for_each(without_addresses),
        _ => {}
    }
}

fn truncate(value: &mut Value, keep: usize) {
    if let Some(list) = value.as_array_mut() {
        list.truncate(keep);
    }
}

/// Captures real replies for the frontend's mapping spec
/// (`src/app/ft/data/catalog.contract.spec.ts`) from a COPY of a real
/// database, and checks on real data what the seeded tests check on a few
/// rows. Nothing from the `sources` table and no address is written.
///
/// `OPEN_TV_TEST_DB=/path/to/COPY.sqlite CONTRACT_FIXTURE=/path/out.json cargo test capture_real_copy_replies -- --ignored --nocapture`
#[test]
#[ignore]
fn capture_real_copy_replies() {
    let (Ok(_), Ok(out)) = (
        std::env::var("OPEN_TV_TEST_DB"),
        std::env::var("CONTRACT_FIXTURE"),
    ) else {
        println!("OPEN_TV_TEST_DB and CONTRACT_FIXTURE not set, nothing to capture");
        return;
    };
    let _guard = db_test();
    let (_app, webview) = app();
    let source_ids: Vec<i64> = items(&ok(&webview, "get_sources", json!({})))
        .iter()
        .filter(|source| source["enabled"] == true)
        .map(|source| source["id"].as_i64().unwrap())
        .collect();
    let timed = |command: &str, payload: Value| {
        let started = std::time::Instant::now();
        let reply = ok(&webview, command, payload);
        println!(
            "{command:>16} {:>8.1} ms",
            started.elapsed().as_secs_f64() * 1000.0
        );
        reply
    };
    let browse_request = |media_type: u8, limit: u32, facets: bool| {
        json!({ "request": {
            "source_ids": source_ids,
            "media_types": [media_type],
            "view": 0,
            "group_id": null,
            "sort": if media_type == 0 { 2 } else { 0 },
            "offset": 0,
            "limit": limit,
            "include_total": true,
            "collapse_variants": true,
            "include_facets": facets
        }})
    };
    let mut fixture = serde_json::Map::new();

    let mut grouped = timed(
        "search_grouped",
        json!({ "request": {
            "query": "espn",
            "source_ids": source_ids,
            "scope": null,
            "limit": 3,
            "collapse_variants": true
        }}),
    );
    truncate(&mut grouped["categories"], 3);
    fixture.insert("search_grouped".into(), grouped);

    let mut mismatched = 0;
    let mut checked = 0;
    for (key, media_type) in [
        ("browse_live", 0),
        ("browse_movie", 1),
        ("browse_series", 2),
    ] {
        let page = timed("browse", browse_request(media_type, 120, false));
        for item in items(&page["items"]) {
            assert_item(item);
            serde_json::from_value::<Channel>(item.clone()).unwrap();
            let versions = ok(&webview, "get_variants", json!({ "channelId": item["id"] }));
            checked += 1;
            if items(&versions["variants"]).len() as u64 != item["variant_count"].as_u64().unwrap()
            {
                mismatched += 1;
            }
        }
        if media_type == 1 {
            let several = items(&page["items"])
                .iter()
                .find(|item| item["variant_count"].as_u64().unwrap() > 1);
            if let Some(item) = several {
                let variants = timed("get_variants", json!({ "channelId": item["id"] }));
                fixture.insert("get_variants".into(), variants);
            }
        }
        let mut page = page;
        truncate(&mut page["items"], 3);
        fixture.insert(key.into(), page);
        let mut categories = timed(
            "list_categories",
            json!({ "request": {
                "source_ids": source_ids,
                "media_type": media_type,
                "collapse_variants": true
            }}),
        );
        truncate(&mut categories, 4);
        fixture.insert(format!("list_categories_{media_type}"), categories);
    }
    let mut facets = timed("browse", browse_request(1, 1, true));
    truncate(&mut facets["facets"]["prefixes"], 4);
    truncate(&mut facets["facets"]["categories"], 4);
    fixture.insert("browse_facets".into(), facets);

    let mut events = timed(
        "list_events",
        json!({ "request": {
            "source_ids": source_ids,
            "states": ["live", "upcoming"],
            "upcoming_hours": 12,
            "family": null,
            "prefixes": [],
            "personalise": true,
            "only_preferred": false,
            "offset": 0,
            "limit": 120,
            "collapse_variants": true
        }}),
    );
    println!("events listed: {}", events["total"]);
    for item in items(&events["items"]) {
        assert_item(item);
        let versions = ok(&webview, "get_variants", json!({ "channelId": item["id"] }));
        checked += 1;
        if items(&versions["variants"]).len() as u64 != item["variant_count"].as_u64().unwrap() {
            mismatched += 1;
        }
    }
    truncate(&mut events["items"], 4);
    truncate(&mut events["families"], 4);
    fixture.insert("list_events".into(), events);

    let mut rows = timed("get_home_rows", json!({}));
    for row in rows.as_array_mut().unwrap() {
        items(&row["channels"]).iter().for_each(assert_item);
        truncate(&mut row["channels"], 3);
        if row.get("progress").is_some() {
            truncate(&mut row["progress"], 3);
        }
    }
    truncate(&mut rows, 4);
    fixture.insert("get_home_rows".into(), rows);
    println!("variant_count differs from get_variants for {mismatched} of {checked} listed items");

    fixture.insert(
        "get_live_preferences".into(),
        timed("get_live_preferences", json!({})),
    );
    let mut suggestions = timed(
        "suggest_live_preferences",
        json!({ "request": { "source_ids": source_ids, "country": "en-US" } }),
    );
    truncate(&mut suggestions["prefixes"], 4);
    truncate(&mut suggestions["families"], 4);
    for list in ["prefixes", "families", "teams"] {
        truncate(&mut suggestions["learned"][list], 3);
    }
    fixture.insert("suggest_live_preferences".into(), suggestions);
    let mut followable = timed(
        "list_followable",
        json!({ "request": { "source_ids": source_ids, "team_query": null, "limit": 200 } }),
    );
    for list in ["prefixes", "families", "teams"] {
        truncate(&mut followable[list], 4);
    }
    fixture.insert("list_followable".into(), followable);

    let mut fixture = Value::Object(fixture);
    without_addresses(&mut fixture);
    let text = serde_json::to_string_pretty(&fixture).unwrap();
    assert!(!text.contains("username") && !text.contains("password"));
    std::fs::write(&out, text).unwrap();
    println!("wrote {out}");
}

/// Two things the frontend works out for itself, checked on a COPY of a
/// real database: the family of every event slot (item-actions.service.ts:98
/// against `event_slot::family_label`), and where a letter starts in a list
/// sorted by name (`letterOffset`, catalog.service.ts:405-427).
///
/// `OPEN_TV_TEST_DB=/path/to/COPY.sqlite cargo test verify_real_copy_families_and_letters -- --ignored --nocapture`
#[test]
#[ignore]
fn verify_real_copy_families_and_letters() {
    if std::env::var("OPEN_TV_TEST_DB").is_err() {
        println!("OPEN_TV_TEST_DB not set, nothing to verify");
        return;
    }
    let _guard = db_test();
    let (_app, webview) = app();
    let source_ids: Vec<i64> = items(&ok(&webview, "get_sources", json!({})))
        .iter()
        .filter(|source| source["enabled"] == true)
        .map(|source| source["id"].as_i64().unwrap())
        .collect();
    let all_pages = |request: Value| {
        let mut all = Vec::new();
        loop {
            let mut request = request.clone();
            request["offset"] = json!(all.len());
            let page = ok(&webview, "browse", json!({ "request": request }));
            let batch = items(&page["items"]).clone();
            let done = batch.len() < 200;
            all.extend(batch);
            if done {
                return all;
            }
        }
    };

    // Every event slot there is, whatever its state.
    let slots: std::collections::BTreeSet<String> = all_pages(json!({
        "event_states": ["live", "upcoming", "ended", "empty"],
        "source_ids": source_ids,
        "media_types": [0],
        "sort": 2,
        "limit": 200,
        "include_total": false,
        "collapse_variants": false
    }))
    .iter()
    .filter_map(|item| Some(item.get("event")?["slot"].as_str()?.to_string()))
    .filter(|slot| !slot.is_empty())
    .collect();
    let mut differing = Vec::new();
    let mut families = std::collections::BTreeSet::new();
    for slot in &slots {
        let backend = crate::event_slot::family_label(slot);
        let frontend = frontend_family(slot);
        families.insert(backend.clone());
        if crate::search_text::fold(&backend) != crate::search_text::fold(&frontend) {
            differing.push(format!(
                "{slot:?}: frontend {frontend:?}, backend {backend:?}"
            ));
        }
    }
    println!(
        "{} slots, {} families; the frontend's family differs for {}",
        slots.len(),
        families.len(),
        differing.len()
    );
    differing
        .iter()
        .take(40)
        .for_each(|line| println!("  {line}"));
    // What `set_live_preferences` stores is what was sent.
    let unchanged = slots
        .iter()
        .map(|slot| frontend_family(slot))
        .all(|family| family.split_whitespace().collect::<Vec<_>>().join(" ") == family);
    println!("every frontend family is stored unchanged: {unchanged}");

    // The A to Z lists as catalog.service.ts:375-394 asks for them: by title
    // (sort 3), collapsed, with the letter offsets on the first page. The
    // browse page jumps straight to an offset (browse/browse.ts `jump`).
    for (kind, media_type) in [("films", 1_u8), ("series", 2)] {
        let request = json!({
            "source_ids": source_ids,
            "media_types": [media_type],
            "view": 0,
            "group_id": null,
            "sort": 3,
            "offset": 0,
            "limit": 200,
            "include_total": true,
            "collapse_variants": true,
            "include_letter_offsets": true
        });
        let first = ok(&webview, "browse", json!({ "request": request }));
        let listed = all_pages(request);
        assert_eq!(first["total"].as_u64().unwrap() as usize, listed.len());
        // The backend's own key for each listed row.
        let keys: Vec<String> = listed
            .iter()
            .map(|item| {
                crate::search_text::derive(item["name"].as_str().unwrap(), media_type, false, 0)
                    .sort_title
            })
            .collect();
        let initial = |key: &str| -> String {
            crate::search_text::fold(&key.chars().take(1).collect::<String>())
                .chars()
                .next()
                .filter(|c| c.is_alphabetic())
                .map(|c| c.to_uppercase().collect())
                .unwrap_or_else(|| "#".to_string())
        };
        let out_of_order: Vec<usize> = (1..keys.len()).filter(|&i| keys[i - 1] > keys[i]).collect();
        println!(
            "{kind}: {} titles; {} adjacent pairs out of title order",
            keys.len(),
            out_of_order.len()
        );
        for &i in out_of_order.iter().take(8) {
            println!("  row {i}: {:?} after {:?}", keys[i], keys[i - 1]);
        }
        let letters = items(&first["letter_offsets"]);
        let mut wrong = 0;
        for entry in letters {
            let letter = entry["letter"].as_str().unwrap();
            let offset = entry["offset"].as_u64().unwrap() as usize;
            let at = keys.get(offset).map(|key| initial(key));
            let before = offset.checked_sub(1).map(|i| initial(&keys[i]));
            if at.as_deref() != Some(letter) || before.as_deref() == Some(letter) {
                wrong += 1;
                println!(
                    "  {letter}: offset {offset} holds {:?}, the row before {:?}",
                    keys.get(offset),
                    offset.checked_sub(1).map(|i| &keys[i])
                );
            }
        }
        let present: std::collections::BTreeSet<String> =
            keys.iter().map(|key| initial(key)).collect();
        let offered: std::collections::BTreeSet<String> = letters
            .iter()
            .map(|entry| entry["letter"].as_str().unwrap().to_string())
            .collect();
        println!(
            "{kind}: {} letters offered ({}), {wrong} wrong; initials present but not offered: {:?}",
            letters.len(),
            offered.iter().cloned().collect::<String>(),
            present.difference(&offered).collect::<Vec<_>>()
        );
    }
}

/// The offline download commands, with the argument names and shapes agreed
/// with the interface: `enqueue_download { channelId, path }`,
/// `pause_download` / `resume_download` / `retry_download` /
/// `cancel_download { id }`, `delete_download { id, deleteFile }`,
/// `list_downloads`, `downloads_summary`, and the `downloads-changed` event.
#[test]
fn offline_downloads_use_the_agreed_arguments_and_shapes() {
    let _guard = db_test();
    let (app, webview) = app();
    let name = "contract-offline";
    let catalog = seed(add_source(&webview, name), name);
    let source_id = catalog.source_id;
    let dir = temp_dir("offline");
    let conn = sql::get_conn().unwrap();
    conn.execute("DELETE FROM downloads", []).unwrap();
    // `downloads_summary` reports the default folder: point it at a scratch
    // directory instead of the user's Videos folder.
    conn.execute(
        "INSERT INTO settings (key, value) VALUES ('recordingPath', ?1) \
         ON CONFLICT(key) DO UPDATE SET value = ?1",
        [dir.to_string_lossy().to_string()],
    )
    .unwrap();
    let id_of = |name: &str| -> i64 {
        conn.query_row(
            "SELECT id FROM channels WHERE source_id = ?1 AND name = ?2",
            rusqlite::params![source_id, name],
            |row| row.get(0),
        )
        .unwrap()
    };
    let film = id_of("EN - Solo Film - 2001");
    let other_film = id_of("EN - Joker - 2019");
    let live = id_of("US - ESPN HD");
    let body = vec![9_u8; 48 * 1024];
    conn.execute(
        "UPDATE channels SET url = ?2 WHERE id = ?1",
        rusqlite::params![film, serve_once(body.clone())],
    )
    .unwrap();

    let seen = Arc::new(StdMutex::new(Vec::<Value>::new()));
    let sink = seen.clone();
    app.listen_any("downloads-changed", move |event| {
        sink.lock()
            .unwrap()
            .push(serde_json::from_str(event.payload()).unwrap());
    });

    // Nothing runs yet: the queue is started further down.
    let chosen = dir.join("chosen name.mkv");
    let queued = ok(
        &webview,
        "enqueue_download",
        json!({ "channelId": other_film, "path": chosen.to_string_lossy() }),
    );
    assert_eq!(queued["state"], "queued");
    assert_eq!(queued["kind"], 1);
    assert_eq!(queued["channel_id"], other_film);
    assert_eq!(queued["source_id"], source_id);
    assert_eq!(queued["title"], "EN - Joker - 2019");
    assert_eq!(queued["path"], chosen.to_string_lossy().as_ref());
    assert_eq!(queued["bytes_done"], 0);
    assert!(queued["created_at"].as_i64().unwrap() > 1_700_000_000);
    for absent in [
        "url",
        "item_key",
        "bytes_total",
        "error",
        "paused_reason",
        "finished_at",
    ] {
        assert!(queued.get(absent).is_none(), "{absent} in {queued}");
    }
    let id = queued["id"].as_i64().unwrap();
    // `path: null` and no `path` at all both mean "pick a name for me"
    let again = ok(
        &webview,
        "enqueue_download",
        json!({ "channelId": other_film, "path": null }),
    );
    assert_eq!(again["id"], id, "the same title is not queued twice");
    let error = body_error(&webview, "enqueue_download", json!({ "channelId": live }));
    assert!(
        error.contains("Live channels cannot be downloaded"),
        "{error}"
    );

    let paused = ok(&webview, "pause_download", json!({ "id": id }));
    assert_eq!(
        (&paused["state"], &paused["paused_reason"]),
        (&json!("paused"), &json!("user"))
    );
    let resumed = ok(&webview, "resume_download", json!({ "id": id }));
    assert_eq!(resumed["state"], "queued");
    assert!(resumed.get("paused_reason").is_none());
    assert_eq!(
        ok(&webview, "retry_download", json!({ "id": id }))["state"],
        "queued"
    );
    assert_eq!(
        ok(&webview, "cancel_download", json!({ "id": id })),
        Value::Null
    );
    assert_eq!(ok(&webview, "list_downloads", json!({})), json!([]));
    let error = body_error(&webview, "pause_download", json!({ "id": id }));
    assert!(error.contains("no longer exists"), "{error}");

    // A real transfer from a server on this machine.
    downloads::engine::start(app.handle().clone());
    let removed = Arc::new(StdMutex::new(Vec::<Value>::new()));
    let sink = removed.clone();
    app.listen_any("downloads-removed", move |event| {
        sink.lock()
            .unwrap()
            .push(serde_json::from_str(event.payload()).unwrap());
    });
    let queued = ok(&webview, "enqueue_download", json!({ "channelId": film }));
    let id = queued["id"].as_i64().unwrap();
    let expected_path = dir.join("EN - Solo Film - 2001.mp4");
    assert_eq!(queued["path"], expected_path.to_string_lossy().as_ref());
    let started = std::time::Instant::now();
    let done = loop {
        let list = ok(&webview, "list_downloads", json!({}));
        let row = items(&list)[0].clone();
        if row["state"] == "done" {
            break row;
        }
        assert!(started.elapsed().as_secs() < 15, "never finished: {row}");
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert_eq!(done["id"], id);
    assert_eq!(done["bytes_done"], body.len());
    assert_eq!(done["bytes_total"], body.len());
    assert!(done["finished_at"].as_i64().is_some());
    assert_eq!(std::fs::read(&expected_path).unwrap(), body);

    let events = seen.lock().unwrap().clone();
    let states: Vec<&str> = events
        .iter()
        .filter(|event| event["id"] == id)
        .map(|event| event["state"].as_str().unwrap())
        .collect();
    assert_eq!(states.first(), Some(&"queued"));
    assert!(states.contains(&"downloading"));
    assert_eq!(states.last(), Some(&"done"));
    assert!(events.iter().all(|event| event.get("url").is_none()));

    let summary = ok(&webview, "downloads_summary", json!({}));
    assert_eq!(summary["used_bytes"], body.len());
    assert_eq!(summary["folder"], dir.to_string_lossy().as_ref());
    #[cfg(unix)]
    assert!(summary["free_bytes"].as_u64().unwrap() > 0);

    // `reveal_download { id }` and `open_downloads_folder` hand the path to
    // the system's file manager as an argument (recorded here, not run).
    downloads::engine::LAUNCHED.lock().unwrap().clear();
    assert_eq!(
        ok(&webview, "reveal_download", json!({ "id": id })),
        Value::Null
    );
    assert_eq!(
        ok(&webview, "open_downloads_folder", json!({})),
        Value::Null
    );
    let launched = downloads::engine::LAUNCHED.lock().unwrap().clone();
    assert_eq!(launched.len(), 2);
    assert_eq!(launched[0].1.last().unwrap(), expected_path.as_os_str());
    assert_eq!(launched[1].1.last().unwrap(), dir.as_os_str());
    let error = body_error(&webview, "reveal_download", json!({ "id": 987_654_321 }));
    assert!(error.contains("no longer exists"), "{error}");

    // `play_download { id }` would start a player for a finished download;
    // here it only has to reach its body.
    let error = body_error(&webview, "play_download", json!({ "id": 987_654_321 }));
    assert!(error.contains("no longer exists"), "{error}");

    // A finished download is deleted, not cancelled.
    let error = body_error(&webview, "cancel_download", json!({ "id": id }));
    assert!(error.contains("Delete it instead"), "{error}");
    assert_eq!(
        ok(
            &webview,
            "delete_download",
            json!({ "id": id, "deleteFile": true })
        ),
        Value::Null
    );
    assert!(!expected_path.exists());
    assert_eq!(ok(&webview, "list_downloads", json!({})), json!([]));
    // `downloads-removed` carries `{ id }` and nothing else
    assert_eq!(*removed.lock().unwrap(), [json!({ "id": id })]);

    conn.execute("DELETE FROM settings WHERE key = 'recordingPath'", [])
        .unwrap();
    drop(conn);
    // This app's queue must not pick up another test's downloads.
    tauri::async_runtime::block_on(downloads::engine::engine(&app.state::<Mutex<AppState>>()))
        .shut_down();
    ok(&webview, "delete_source", json!({ "id": source_id }));
    let _ = std::fs::remove_dir_all(dir);
}

/// Points the downloads folder at a scratch directory and empties the
/// downloads table; puts the settings back when dropped.
struct DownloadsScratch {
    settings: Vec<(String, Option<String>)>,
    dir: std::path::PathBuf,
}

impl DownloadsScratch {
    fn new(tag: &str) -> Self {
        let settings = stored_settings();
        let dir = temp_dir(tag);
        let conn = sql::get_conn().unwrap();
        conn.execute("DELETE FROM downloads", []).unwrap();
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('recordingPath', ?1) \
             ON CONFLICT(key) DO UPDATE SET value = ?1",
            [dir.to_string_lossy().to_string()],
        )
        .unwrap();
        DownloadsScratch { settings, dir }
    }
}

impl Drop for DownloadsScratch {
    fn drop(&mut self) {
        if let Ok(conn) = sql::get_conn() {
            let _ = conn.execute("DELETE FROM downloads", []);
        }
        restore_settings(&self.settings);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn downloads_list(webview: &Webview) -> Vec<Value> {
    // downloads.store.ts:51
    items(&ok(webview, "list_downloads", json!({}))).clone()
}

/// What `Download` (src/app/ft/downloads/downloads.ts:4-26) reads: the
/// required fields with their types, and the optional ones absent, never null.
fn assert_download(download: &Value) {
    assert!(download["id"].is_i64(), "{download}");
    assert!(download["source_id"].is_i64(), "{download}");
    assert!(
        [1, 3].contains(&download["kind"].as_u64().unwrap()),
        "{download}"
    );
    assert!(download["title"].is_string(), "{download}");
    assert!(download["path"].is_string(), "{download}");
    assert!(download["bytes_done"].is_u64(), "{download}");
    assert!(download["created_at"].is_i64(), "{download}");
    let states = [
        "queued",
        "downloading",
        "paused",
        "done",
        "failed",
        "missing",
    ];
    assert!(
        states.contains(&download["state"].as_str().unwrap()),
        "{download}"
    );
    let object = download.as_object().unwrap();
    for (key, value) in object {
        assert!(!value.is_null(), "{key} is null in {download}");
    }
    for number in [
        "channel_id",
        "series_id",
        "season_number",
        "episode_num",
        "finished_at",
    ] {
        assert!(object.get(number).is_none_or(Value::is_i64), "{download}");
    }
    assert!(
        object.get("bytes_total").is_none_or(Value::is_u64),
        "{download}"
    );
    for text in ["series_title", "image", "error"] {
        assert!(object.get(text).is_none_or(Value::is_string), "{download}");
    }
    if let Some(reason) = object.get("paused_reason") {
        assert!(
            ["watching", "user"].contains(&reason.as_str().unwrap()),
            "{download}"
        );
        assert_eq!(download["state"], "paused");
    }
    // Nothing the interface must not see.
    assert!(object.get("url").is_none() && object.get("item_key").is_none());
}

/// The frontend holds downloads by `channel_id` (downloads.store.ts:29-33)
/// and only learns of changes through `downloads-changed`. A refresh gives
/// every catalog row a new id, so the downloads must be announced again.
#[test]
fn downloads_are_announced_again_when_a_refresh_moves_them() {
    let _guard = db_test();
    let scratch = DownloadsScratch::new("dl-refresh");
    let (app, webview) = app();
    // Installs the event hook. The address below is on this machine and
    // refuses connections, so the queue only ever fails locally.
    downloads::engine::start(app.handle().clone());
    let seen = Arc::new(StdMutex::new(Vec::<Value>::new()));
    let sink = seen.clone();
    app.listen_any("downloads-changed", move |event| {
        sink.lock()
            .unwrap()
            .push(serde_json::from_str(event.payload()).unwrap());
    });

    let playlist = scratch.dir.join("films.m3u");
    std::fs::write(
        &playlist,
        "#EXTM3U\n\
         #EXTINF:-1 group-title=\"Films\",Contract Film One\n\
         http://127.0.0.1:9/one.mp4\n\
         #EXTINF:-1 group-title=\"Films\",Contract Film Two\n\
         http://127.0.0.1:9/two.mp4\n",
    )
    .unwrap();
    let name = "contract-dl-refresh";
    ok(
        &webview,
        "get_m3u8",
        json!({ "source": {
            "name": name,
            "enabled": true,
            "source_type": 0,
            "url": playlist.to_string_lossy(),
            "use_tvg_id": false
        }}),
    );
    let source = find_source(&webview, name);
    let film_two = || {
        let films = ok(
            &webview,
            "browse",
            json!({ "request": {
                "source_ids": [source["id"]],
                "media_types": [1],
                "view": 0,
                "group_id": null,
                "sort": 3,
                "offset": 0,
                "limit": 120,
                "include_total": true,
                "collapse_variants": true,
                "include_letter_offsets": true
            }}),
        );
        items(&films["items"])
            .iter()
            .find(|film| film["name"] == "Contract Film Two")
            .unwrap()
            .clone()
    };
    let before = film_two();
    // downloads.store.ts:150 (`path` is null unless the user is asked).
    let queued = ok(
        &webview,
        "enqueue_download",
        json!({ "channelId": before["id"], "path": null }),
    );
    assert_download(&queued);
    assert_eq!(queued["channel_id"], before["id"]);
    assert_eq!(queued["kind"], 1);

    // The provider's list changed: one more film, in front.
    std::fs::write(
        &playlist,
        "#EXTM3U\n\
         #EXTINF:-1 group-title=\"Films\",Contract Film Zero\n\
         http://127.0.0.1:9/zero.mp4\n\
         #EXTINF:-1 group-title=\"Films\",Contract Film One\n\
         http://127.0.0.1:9/one.mp4\n\
         #EXTINF:-1 group-title=\"Films\",Contract Film Two\n\
         http://127.0.0.1:9/two.mp4\n",
    )
    .unwrap();
    // settings-data.service.ts:37
    ok(&webview, "refresh_source", json!({ "source": source }));
    let after = film_two();
    // The rows were written again: the film has another id, and its old id
    // now belongs to a different film.
    assert_ne!(after["id"], before["id"]);
    let other: String = sql::get_conn()
        .unwrap()
        .query_row(
            "SELECT name FROM channels WHERE id = ?1",
            [before["id"].as_i64().unwrap()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(other, "Contract Film One");
    let listed = downloads_list(&webview);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["channel_id"], after["id"]);
    // The interface is told, without asking.
    let told = (0..100).any(|_| {
        let told = seen
            .lock()
            .unwrap()
            .iter()
            .any(|event| event["id"] == queued["id"] && event["channel_id"] == after["id"]);
        if !told {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        told
    });
    assert!(
        told,
        "no downloads-changed event carried the new channel_id"
    );
    seen.lock().unwrap().iter().for_each(assert_download);

    // downloads.store.ts:168
    ok(&webview, "cancel_download", json!({ "id": queued["id"] }));
    assert!(downloads_list(&webview).is_empty());
    tauri::async_runtime::block_on(app.state::<Mutex<AppState>>().lock())
        .downloads
        .shut_down();
    ok(&webview, "delete_source", json!({ "id": source["id"] }));
}

/// Stopping a download that is being played: `cancel_play` with the
/// arguments player.service.ts:83 and :101-104 build from the download as
/// the frontend received it, against the key `play_download` registers the
/// player under. The player itself is not started.
#[test]
fn a_played_download_is_stopped_with_the_frontend_arguments() {
    let _guard = db_test();
    let _scratch = DownloadsScratch::new("dl-stop");
    let (app, webview) = app();
    let name = "contract-dl-stop";
    let catalog = seed(add_source(&webview, name), name);
    let films = ok(
        &webview,
        "browse",
        json!({ "request": { "source_ids": [catalog.source_id], "media_types": [1], "limit": 2 } }),
    );
    let linked = ok(
        &webview,
        "enqueue_download",
        json!({ "channelId": films["items"][0]["id"], "path": null }),
    );
    let unlinked = ok(
        &webview,
        "enqueue_download",
        json!({ "channelId": films["items"][1]["id"], "path": null }),
    );
    let conn = sql::get_conn().unwrap();
    conn.execute(
        "UPDATE downloads SET state = 'done', finished_at = created_at",
        [],
    )
    .unwrap();
    conn.execute(
        "UPDATE downloads SET channel_id = NULL WHERE id = ?1",
        [unlinked["id"].as_i64().unwrap()],
    )
    .unwrap();

    let stop_each = |expect_orphans: bool| {
        for download in downloads_list(&webview) {
            assert_download(&download);
            let id = download["id"].as_i64().unwrap();
            if expect_orphans {
                // A removed source: no catalog row, and a source id no source has.
                assert!(download.get("channel_id").is_none());
                assert_eq!(download["source_id"], -id);
            }
            // What the backend registers the player under.
            let key = crate::mpv::download_play_key(&downloads::get(&conn, id).unwrap());
            let token = tokio_util::sync::CancellationToken::new();
            tauri::async_runtime::block_on(app.state::<Mutex<AppState>>().lock())
                .local_plays
                .insert(key, token.clone());
            // What the frontend sends.
            let channel_id = download
                .get("channel_id")
                .cloned()
                .unwrap_or_else(|| json!(-id));
            assert_eq!(
                ok(
                    &webview,
                    "cancel_play",
                    json!({ "sourceId": download["source_id"], "channelId": channel_id }),
                ),
                Value::Null
            );
            assert!(token.is_cancelled(), "{download}");
        }
    };
    let listed = downloads_list(&webview);
    assert_eq!(listed.len(), 2);
    assert!(
        listed
            .iter()
            .any(|d| d["id"] == linked["id"] && d.get("channel_id").is_some())
    );
    assert!(
        listed
            .iter()
            .any(|d| d["id"] == unlinked["id"] && d.get("channel_id").is_none())
    );
    stop_each(false);

    // The source is deleted: finished downloads are kept.
    ok(
        &webview,
        "delete_source",
        json!({ "id": catalog.source_id }),
    );
    assert_eq!(downloads_list(&webview).len(), 2);
    stop_each(true);
    // Nothing is playing now: the command says so instead of failing on its arguments.
    let error = body_error(
        &webview,
        "cancel_play",
        json!({ "sourceId": -1, "channelId": -1 }),
    );
    assert!(error.contains("no channel found"), "{error}");
}

/// How the frontend finds the download of an episode whose catalog row was
/// replaced (downloads.store.ts:101-114): the series id read from the
/// series' url (item-details.component.ts:104-106), and `season_number` and
/// `episode_num` of the rows `search` lists.
#[test]
fn episode_downloads_carry_what_the_frontend_matches_them_by() {
    let _guard = db_test();
    let _scratch = DownloadsScratch::new("dl-episodes");
    let (_app, webview) = app();
    let name = "contract-dl-episodes";
    let source_id = add_source(&webview, name);
    let series_url = "424242";
    let unnumbered = sql::do_tx(|tx| {
        sql::insert_channel(
            tx,
            test_channel("EN - Dark Matter (2024)", series_url, source_id, 2),
        )?;
        let season = |number: i64, title: &str| Season {
            id: None,
            name: title.to_string(),
            season_number: number,
            image: None,
            series_id: 424242,
            source_id,
        };
        let second = sql::insert_season(tx, season(2, "Season 2"))?;
        let unnumbered = sql::insert_season(tx, season(sql::UNNUMBERED_SEASON, "Specials"))?;
        let episodes: [(&str, i64, Option<i64>); 4] = [
            ("S02 E01 - Arrival", second, Some(1)),
            ("S02 E02 - Departure", second, Some(2)),
            ("S02 - Recap", second, None),
            ("Special - Making of", unnumbered, Some(1)),
        ];
        for (i, (title, season_id, number)) in episodes.iter().enumerate() {
            let url = format!("http://127.0.0.1:9/{name}/{i}.mkv");
            let mut episode = test_channel(title, &url, source_id, 1);
            episode.series_id = Some(424242);
            episode.season_id = Some(*season_id);
            episode.episode_num = *number;
            sql::insert_channel(tx, episode)?;
        }
        sql::analyze(tx)?;
        Ok(unnumbered)
    })
    .unwrap();

    let series_id: i64 = series_url.parse().unwrap();
    let search = |season: Value| {
        // catalog.service.ts: the filters of `seasons` and `episodes`.
        let mut filters = json!({
            "source_ids": [source_id],
            "view_type": 0,
            "media_types": [0, 1, 2],
            "page": 1,
            "use_keywords": false,
            "sort": 2,
            "series_id": series_id
        });
        if !season.is_null() {
            filters["season"] = season;
        }
        items(&ok(&webview, "search", json!({ "filters": filters }))).clone()
    };
    let seasons = search(Value::Null);
    assert_eq!(seasons.len(), 2);
    let mut rows = Vec::new();
    for season in &seasons {
        if season["id"] == unnumbered {
            // No number: the key is absent, on the season and on its episodes.
            assert!(season.get("season_number").is_none());
        } else {
            assert_eq!(season["season_number"], 2);
        }
        for episode in search(season["id"].clone()) {
            assert_eq!(episode.get("season_number"), season.get("season_number"));
            // Episode rows do not say which series they belong to in a way
            // the frontend reads; it passes the series id itself.
            rows.push(episode);
        }
    }
    assert_eq!(rows.len(), 4);

    for row in &rows {
        // downloads.store.ts:150
        let download = ok(
            &webview,
            "enqueue_download",
            json!({ "channelId": row["id"], "path": null }),
        );
        assert_download(&download);
        assert_eq!(download["kind"], 3);
        assert_eq!(download["series_id"], series_id);
        assert_eq!(download["series_title"], "EN - Dark Matter (2024)");
        assert_eq!(download["title"], row["name"]);
        assert_eq!(download.get("season_number"), row.get("season_number"));
        assert_eq!(download.get("episode_num"), row.get("episode_num"));
    }
    // The rows are replaced (a refresh, then the series opened again): the
    // downloads lose their catalog row. The frontend's rule then finds...
    sql::get_conn()
        .unwrap()
        .execute("UPDATE downloads SET channel_id = NULL", [])
        .unwrap();
    let downloads = downloads_list(&webview);
    let found = |row: &Value| -> Vec<&Value> {
        if row.get("episode_num").is_none() {
            return Vec::new();
        }
        downloads
            .iter()
            .filter(|d| {
                d["kind"] == 3
                    && d["series_id"] == series_id
                    && d.get("episode_num") == row.get("episode_num")
                    && match (row.get("season_number"), d.get("season_number")) {
                        (Some(mine), Some(theirs)) => mine == theirs,
                        (None, None) => d["title"] == row["name"],
                        _ => false,
                    }
            })
            .collect()
    };
    for row in &rows {
        let matches = found(row);
        if row.get("episode_num").is_some() {
            // ...exactly its own download, also in a season without a number.
            assert_eq!(matches.len(), 1, "{row}");
            assert_eq!(matches[0]["title"], row["name"]);
        } else {
            // An episode the provider gave no number is not found this way;
            // asking to download it again returns the download it has.
            assert!(matches.is_empty());
            let again = ok(
                &webview,
                "enqueue_download",
                json!({ "channelId": row["id"], "path": null }),
            );
            assert_eq!(again["title"], row["name"]);
            assert_eq!(again["channel_id"], row["id"]);
        }
    }
    assert_eq!(downloads_list(&webview).len(), 4);

    // downloads.store.ts:84
    let summary = ok(&webview, "downloads_summary", json!({}));
    assert!(summary["used_bytes"].is_u64());
    assert!(summary["folder"].is_string());
    assert!(summary.get("free_bytes").is_none_or(Value::is_u64));

    ok(&webview, "delete_source", json!({ "id": source_id }));
}
