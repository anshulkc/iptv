use std::collections::HashMap;

#[cfg(any(target_os = "macos", target_os = "windows"))]
use anyhow::Context;
use anyhow::Error;

use tauri::{AppHandle, Manager, State};
use tokio::sync::Mutex;
use types::{
    AppState, Channel, CustomChannel, CustomChannelExtraData, EPG, EPGNotify, Filters, Group,
    IdName, NetworkInfo, Settings, Source,
};
#[cfg(any(target_os = "macos", target_os = "windows"))]
use {
    std::sync::LazyLock,
    tauri::{
        menu::{Menu, MenuItem},
        tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    },
};

pub mod browse;
pub mod bulk_action_type;
pub mod downloads;
pub mod epg;
pub mod event_slot;
pub mod history;
pub mod live_prefs;
pub mod log;
pub mod m3u;
pub mod media_type;
pub mod mpv;
pub mod restream;
pub mod search_text;
pub mod settings;
pub mod share;
pub mod sort_type;
pub mod source_type;
pub mod sql;
pub mod types;
pub mod utils;
pub mod view_type;
pub mod xtream;

#[cfg(any(target_os = "macos", target_os = "windows"))]
static ENABLE_TRAY_ICON: LazyLock<bool> = LazyLock::new(|| {
    settings::get_settings()
        .and_then(|s| s.enable_tray_icon.context("no value"))
        .unwrap_or(true)
});

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            let window = app.get_webview_window("main").expect("no main window");
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
        }))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            get_m3u8,
            get_m3u8_from_link,
            play,
            get_settings,
            update_settings,
            search,
            search_grouped,
            browse,
            get_variants,
            search_index_status,
            list_categories,
            list_events,
            get_live_preferences,
            set_live_preferences,
            suggest_live_preferences,
            list_followable,
            bulk_update,
            get_xtream,
            refresh_source,
            get_episodes,
            favorite_channel,
            unfavorite_channel,
            source_name_exists,
            get_sources,
            delete_source,
            refresh_all,
            get_enabled_sources,
            toggle_source,
            delete_database,
            add_custom_channel,
            get_custom_channel_extra_data,
            edit_custom_channel,
            delete_custom_channel,
            add_custom_source,
            share_custom_channel,
            group_auto_complete,
            edit_custom_channel,
            edit_custom_group,
            add_custom_group,
            delete_custom_group,
            group_not_empty,
            group_exists,
            share_custom_group,
            share_custom_source,
            import,
            channel_exists,
            update_source,
            get_epg,
            download,
            add_epg,
            remove_epg,
            get_epg_ids,
            on_start_check_epg,
            start_restream,
            stop_restream,
            watch_self,
            get_network_info,
            share_restream,
            add_last_watched,
            backup_favs,
            restore_favs,
            abort_download,
            clear_history,
            is_container,
            cancel_play,
            hide_channel,
            hide_group,
            remove_from_history,
            get_all_expiries,
            get_home_rows,
            get_category_counts,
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
            open_downloads_folder
        ])
        .setup(|app| {
            app.manage(Mutex::new(AppState {
                ..Default::default()
            }));
            history::prune();
            downloads::engine::start(app.handle().clone());
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            if *ENABLE_TRAY_ICON {
                let _ = build_tray_icon(app);
            }
            Ok(())
        })
        .on_window_event(|_window, event| match event {
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            tauri::WindowEvent::CloseRequested { api, .. } => {
                if !*ENABLE_TRAY_ICON {
                    return;
                }

                _window.hide().unwrap();
                api.prevent_close();
            }
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|_app, event| match event {
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => {
                if !*ENABLE_TRAY_ICON {
                    return;
                }
                let window = _app.get_webview_window("main").expect("no main window");
                let _ = window.show();
                let _ = window.set_focus();
            }
            _ => {}
        });
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn build_tray_icon(app: &mut tauri::App) -> anyhow::Result<()> {
    let quit_i = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let show_i = MenuItem::with_id(app, "show", "Show", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show_i, &quit_i])?;
    TrayIconBuilder::new()
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "quit" => {
                app.exit(0);
            }
            "show" => {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.unminimize();
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| match event {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } => {
                let app = tray.app_handle();
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.unminimize();
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            _ => {}
        })
        .icon(app.default_window_icon().unwrap().clone())
        .build(app)?;
    Ok(())
}

fn map_err_frontend(e: Error) -> String {
    return format!("{:?}", e);
}

#[tauri::command(async)]
fn get_m3u8(source: Source) -> Result<(), String> {
    m3u::read_m3u8(source, false).map_err(map_err_frontend)
}

#[tauri::command]
async fn get_m3u8_from_link(source: Source) -> Result<(), String> {
    m3u::get_m3u8_from_link(source, false)
        .await
        .map_err(map_err_frontend)
}

#[tauri::command]
async fn play(
    channel: Channel,
    record: bool,
    record_path: Option<String>,
    state: State<'_, Mutex<AppState>>,
) -> Result<(), String> {
    let event = history::start_event(channel.id);
    let started = std::time::Instant::now();
    let result = mpv::play(channel, record, record_path, state).await;
    history::finish_event(event, started.elapsed().as_secs(), result.is_err());
    result.map_err(map_err_frontend)
}

#[tauri::command(async)]
fn get_settings() -> Result<Settings, String> {
    settings::get_settings().map_err(map_err_frontend)
}

#[tauri::command(async)]
fn update_settings(settings: Settings) -> Result<(), String> {
    settings::update_settings(settings).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn search(filters: Filters) -> Result<Vec<Channel>, String> {
    sql::search(filters).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn search_grouped(
    request: browse::GroupedSearchRequest,
) -> Result<browse::GroupedSearchResult, String> {
    browse::search_grouped(request).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn browse(request: browse::BrowseRequest) -> Result<browse::BrowsePage, String> {
    browse::browse(request).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn get_variants(channel_id: i64) -> Result<browse::Variants, String> {
    browse::get_variants(channel_id).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn list_categories(request: browse::CategoriesRequest) -> Result<Vec<browse::Category>, String> {
    browse::list_categories(request).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn list_events(request: browse::EventsRequest) -> Result<browse::EventsPage, String> {
    browse::list_events(request).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn get_live_preferences() -> Result<live_prefs::LivePreferences, String> {
    live_prefs::get_live_preferences().map_err(map_err_frontend)
}

#[tauri::command(async)]
fn set_live_preferences(
    preferences: live_prefs::LivePreferences,
) -> Result<live_prefs::LivePreferences, String> {
    live_prefs::set_live_preferences(preferences).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn suggest_live_preferences(
    request: live_prefs::SuggestRequest,
) -> Result<live_prefs::Suggestions, String> {
    live_prefs::suggest_live_preferences(request).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn list_followable(
    request: live_prefs::FollowableRequest,
) -> Result<live_prefs::Followable, String> {
    live_prefs::list_followable(request).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn search_index_status() -> Result<browse::SearchIndexStatus, String> {
    browse::search_index_status().map_err(map_err_frontend)
}

#[tauri::command(async)]
fn bulk_update(filters: Filters, action: u8) -> Result<(), String> {
    sql::bulk_update(filters, action).map_err(map_err_frontend)
}

#[tauri::command]
async fn get_xtream(source: Source) -> Result<(), String> {
    xtream::get_xtream(source, false)
        .await
        .map_err(map_err_frontend)
}

#[tauri::command]
async fn refresh_source(source: Source, state: State<'_, Mutex<AppState>>) -> Result<(), String> {
    let result = utils::refresh_source(source).await;
    // A refresh gives every catalog row a new id and points the downloads
    // at the new rows: tell the interface, also after a partial failure.
    downloads::engine::announce_all(&state).await;
    result.map_err(map_err_frontend)
}

#[tauri::command]
async fn refresh_all(state: State<'_, Mutex<AppState>>) -> Result<(), String> {
    let result = utils::refresh_all().await;
    downloads::engine::announce_all(&state).await;
    result.map_err(map_err_frontend)
}

#[tauri::command]
async fn get_episodes(channel: Channel, state: State<'_, Mutex<AppState>>) -> Result<(), String> {
    let result = xtream::get_episodes(channel).await;
    // Fetched episode rows are new: their downloads now point at them.
    downloads::engine::announce_all(&state).await;
    result.map_err(map_err_frontend)
}

#[tauri::command(async)]
fn favorite_channel(channel_id: i64) -> Result<(), String> {
    sql::favorite_channel(channel_id, true).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn unfavorite_channel(channel_id: i64) -> Result<(), String> {
    sql::favorite_channel(channel_id, false).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn hide_channel(id: i64, hidden: bool) -> Result<(), String> {
    sql::hide_channel(id, hidden).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn hide_group(id: i64, hidden: bool) -> Result<(), String> {
    sql::hide_group(id, hidden).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn remove_from_history(id: i64) -> Result<(), String> {
    sql::remove_last_watched(id)
        .and_then(|_| history::remove_channel_events(id))
        .map_err(map_err_frontend)
}

#[tauri::command(async)]
fn source_name_exists(name: String) -> Result<bool, String> {
    sql::source_name_exists(&name).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn get_sources() -> Result<Vec<Source>, String> {
    sql::get_sources().map_err(map_err_frontend)
}

#[tauri::command(async)]
fn get_enabled_sources() -> Result<Vec<Source>, String> {
    sql::get_enabled_sources().map_err(map_err_frontend)
}

#[tauri::command]
async fn delete_source(id: i64, state: State<'_, Mutex<AppState>>) -> Result<(), String> {
    // Unfinished downloads of the source go first, so nothing is still
    // transferring from it while its rows are deleted.
    let result = downloads::engine::remove_source(&state, id)
        .await
        .and_then(|_| sql::delete_source(id))
        .and_then(|_| history::delete_source_events(id));
    // The finished downloads that are kept lost their catalog row and source.
    downloads::engine::announce_all(&state).await;
    result.map_err(map_err_frontend)
}

#[tauri::command]
async fn enqueue_download(
    channel_id: i64,
    path: Option<String>,
    state: State<'_, Mutex<AppState>>,
) -> Result<downloads::Download, String> {
    downloads::engine::enqueue(&state, channel_id, path)
        .await
        .map_err(map_err_frontend)
}

#[tauri::command(async)]
fn list_downloads() -> Result<Vec<downloads::Download>, String> {
    downloads::list_downloads().map_err(map_err_frontend)
}

#[tauri::command(async)]
fn downloads_summary() -> Result<downloads::Summary, String> {
    downloads::downloads_summary().map_err(map_err_frontend)
}

#[tauri::command]
async fn pause_download(
    id: i64,
    state: State<'_, Mutex<AppState>>,
) -> Result<downloads::Download, String> {
    downloads::engine::pause(&state, id)
        .await
        .map_err(map_err_frontend)
}

#[tauri::command]
async fn resume_download(
    id: i64,
    state: State<'_, Mutex<AppState>>,
) -> Result<downloads::Download, String> {
    downloads::engine::resume(&state, id)
        .await
        .map_err(map_err_frontend)
}

#[tauri::command]
async fn retry_download(
    id: i64,
    state: State<'_, Mutex<AppState>>,
) -> Result<downloads::Download, String> {
    downloads::engine::retry(&state, id)
        .await
        .map_err(map_err_frontend)
}

/// Plays a finished download from its file. Unlike `play` it needs no
/// channel, so it works when the item is not in the catalog right now.
#[tauri::command]
async fn play_download(id: i64, state: State<'_, Mutex<AppState>>) -> Result<(), String> {
    let download = downloads::engine::playable(&state, id)
        .await
        .map_err(map_err_frontend)?;
    let event = history::start_event(download.channel_id);
    let started = std::time::Instant::now();
    let result = mpv::play_download(download, state).await;
    history::finish_event(event, started.elapsed().as_secs(), result.is_err());
    result.map_err(map_err_frontend)
}

/// Shows a download's file in the system's file manager.
#[tauri::command]
async fn reveal_download(id: i64) -> Result<(), String> {
    downloads::engine::reveal(id)
        .await
        .map_err(map_err_frontend)
}

/// Opens the folder `downloads_summary` reports.
#[tauri::command]
async fn open_downloads_folder() -> Result<(), String> {
    downloads::engine::open_folder()
        .await
        .map_err(map_err_frontend)
}

#[tauri::command]
async fn cancel_download(id: i64, state: State<'_, Mutex<AppState>>) -> Result<(), String> {
    downloads::engine::cancel(&state, id)
        .await
        .map_err(map_err_frontend)
}

#[tauri::command]
async fn delete_download(
    id: i64,
    delete_file: bool,
    state: State<'_, Mutex<AppState>>,
) -> Result<(), String> {
    downloads::engine::delete(&state, id, delete_file)
        .await
        .map_err(map_err_frontend)
}

#[tauri::command(async)]
fn toggle_source(value: bool, source_id: i64) -> Result<(), String> {
    sql::set_source_enabled(value, source_id).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn delete_database() -> Result<(), String> {
    utils::create_nuke_request().map_err(map_err_frontend)
}

#[tauri::command(async)]
fn add_custom_channel(channel: CustomChannel) -> Result<(), String> {
    sql::do_tx(|tx| sql::add_custom_channel(tx, channel)).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn edit_custom_channel(channel: CustomChannel) -> Result<(), String> {
    sql::edit_custom_channel(channel).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn delete_custom_channel(id: i64) -> Result<(), String> {
    sql::delete_custom_channel(id).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn get_custom_channel_extra_data(
    id: i64,
    group_id: Option<i64>,
) -> Result<CustomChannelExtraData, String> {
    sql::get_custom_channel_extra_data(id, group_id).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn add_custom_source(name: String) -> Result<(), String> {
    sql::do_tx(|tx| sql::create_or_find_source_by_name(tx, &mut sql::get_custom_source(name)))
        .map_err(map_err_frontend)?;
    Ok(())
}

#[tauri::command(async)]
fn share_custom_channel(channel: Channel, path: String) -> Result<(), String> {
    share::share_custom_channel(channel, path).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn group_auto_complete(query: Option<String>, source_id: i64) -> Result<Vec<IdName>, String> {
    sql::group_auto_complete(query, source_id).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn edit_custom_group(group: Group) -> Result<(), String> {
    sql::edit_custom_group(group).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn add_custom_group(group: Group) -> Result<(), String> {
    sql::do_tx(|tx| {
        sql::add_custom_group(tx, group)?;
        Ok(())
    })
    .map_err(map_err_frontend)
}

#[tauri::command(async)]
fn delete_custom_group(
    id: i64,
    new_id: Option<i64>,
    do_channels_update: bool,
) -> Result<(), String> {
    sql::delete_custom_group(id, new_id, do_channels_update).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn group_not_empty(id: i64) -> Result<bool, String> {
    sql::group_not_empty(id).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn group_exists(name: String, source_id: i64) -> Result<bool, String> {
    sql::group_exists(&name, source_id).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn share_custom_group(group: Channel, path: String) -> Result<(), String> {
    share::share_custom_group(group, path).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn share_custom_source(source: Source, path: String) -> Result<(), String> {
    share::share_custom_source(source, path).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn import(
    path: String,
    source_id: Option<i64>,
    name_override: Option<String>,
) -> Result<(), String> {
    share::import(path, source_id, name_override).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn channel_exists(name: String, url: String, source_id: i64) -> Result<bool, String> {
    sql::channel_exists(&name, &url, source_id).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn update_source(source: Source) -> Result<(), String> {
    sql::update_source(source).map_err(map_err_frontend)
}

#[tauri::command]
async fn get_epg(channel: Channel) -> Result<Vec<EPG>, String> {
    xtream::get_epg(channel).await.map_err(map_err_frontend)
}

#[tauri::command]
async fn download<R: tauri::Runtime>(
    state: State<'_, Mutex<AppState>>,
    app: AppHandle<R>,
    channel: Channel,
    download_id: String,
    path: Option<String>,
) -> Result<(), String> {
    utils::download(state.clone(), app, channel, &download_id, path)
        .await
        .map_err(map_err_frontend)
}

#[tauri::command]
async fn abort_download(
    state: State<'_, Mutex<AppState>>,
    source_id: i64,
    download_id: String,
) -> Result<(), String> {
    mpv::cancel_play(source_id, download_id, state)
        .await
        .map_err(map_err_frontend)
}

#[tauri::command]
async fn add_epg(
    state: State<'_, Mutex<AppState>>,
    app: AppHandle,
    epg: EPGNotify,
) -> Result<(), String> {
    epg::add_epg(state, app, epg)
        .await
        .map_err(map_err_frontend)
}

#[tauri::command(async)]
async fn remove_epg(
    state: State<'_, Mutex<AppState>>,
    app: AppHandle,
    epg_id: String,
) -> Result<(), String> {
    epg::remove_epg(state, app, epg_id)
        .await
        .map_err(map_err_frontend)
}

#[tauri::command(async)]
fn get_epg_ids() -> Result<Vec<String>, String> {
    sql::get_epg_ids().map_err(map_err_frontend)
}

#[tauri::command]
async fn on_start_check_epg(
    state: State<'_, Mutex<AppState>>,
    app: AppHandle,
) -> Result<(), String> {
    epg::on_start_check_epg(state, app)
        .await
        .map_err(map_err_frontend)
}

#[tauri::command]
async fn start_restream(
    port: u16,
    state: State<'_, Mutex<AppState>>,
    app: AppHandle,
    channel: Channel,
) -> Result<(), String> {
    crate::restream::start_restream(port, state, app, channel)
        .await
        .map_err(map_err_frontend)
}

#[tauri::command]
async fn stop_restream(state: State<'_, Mutex<AppState>>) -> Result<(), String> {
    crate::restream::stop_restream(state)
        .await
        .map_err(map_err_frontend)
}

#[tauri::command]
async fn watch_self(port: u16, state: State<'_, Mutex<AppState>>) -> Result<(), String> {
    restream::watch_self(port, state)
        .await
        .map_err(map_err_frontend)
}

#[tauri::command]
async fn get_network_info() -> Result<NetworkInfo, String> {
    restream::get_network_info().await.map_err(map_err_frontend)
}

#[tauri::command(async)]
fn share_restream(address: String, channel: Channel, path: String) -> Result<(), String> {
    restream::share_restream(address, channel, path).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn add_last_watched(id: i64) -> Result<(), String> {
    sql::add_last_watched(id).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn get_home_rows() -> Result<Vec<browse::HomeRowItems>, String> {
    browse::get_home_rows().map_err(map_err_frontend)
}

#[tauri::command(async)]
fn get_category_counts() -> Result<Vec<history::CategoryCount>, String> {
    history::get_category_counts().map_err(map_err_frontend)
}

#[tauri::command(async)]
fn backup_favs(id: i64, path: String) -> Result<(), String> {
    utils::backup_favs(id, path).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn restore_favs(id: i64, path: String) -> Result<(), String> {
    utils::restore_favs(id, path).map_err(map_err_frontend)
}

#[tauri::command(async)]
fn clear_history() -> Result<(), String> {
    sql::clear_history()
        .and_then(|_| history::clear_events())
        .map_err(map_err_frontend)
}

#[tauri::command(async)]
fn is_container() -> bool {
    utils::is_container()
}

#[tauri::command]
async fn cancel_play(
    source_id: i64,
    channel_id: i64,
    state: State<'_, Mutex<AppState>>,
) -> Result<(), String> {
    mpv::cancel_play(source_id, channel_id.to_string(), state)
        .await
        .map_err(map_err_frontend)
}

#[tauri::command]
async fn get_all_expiries() -> Result<HashMap<i64, i64>, String> {
    xtream::get_all_expiries().await.map_err(map_err_frontend)
}

#[cfg(test)]
mod ipc_contract_tests;

#[cfg(test)]
mod test_ipc {
    use super::*;
    use crate::sql::test_sql::{db_test, seed_variants};
    use serde_json::{Value, json};
    use tauri::ipc::{CallbackFn, InvokeBody};
    use tauri::test::{INVOKE_KEY, get_ipc_response, mock_builder, mock_context, noop_assets};
    use tauri::webview::InvokeRequest;

    /// Sends `payload` to `command` the way the webview does and returns the
    /// JSON reply (or the error value).
    fn invoke(
        webview: &tauri::WebviewWindow<tauri::test::MockRuntime>,
        command: &str,
        payload: Value,
    ) -> Result<Value, Value> {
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

    /// The exact payloads the frontend sends: a `request` object with
    /// snake_case fields, and `channelId` (camelCase) for a bare argument.
    #[test]
    fn browse_commands_accept_the_frontend_payloads() {
        let _guard = db_test();
        let source_id = seed_variants("ipc");
        let app = mock_builder()
            .invoke_handler(tauri::generate_handler![
                search_grouped,
                browse,
                get_variants,
                list_categories,
                search_index_status,
                get_home_rows,
                list_events,
                get_live_preferences,
                set_live_preferences,
                suggest_live_preferences,
                list_followable,
            ])
            .build(mock_context(noop_assets()))
            .unwrap();
        let webview = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();

        let grouped = invoke(
            &webview,
            "search_grouped",
            json!({ "request": {
                "query": "joker",
                "source_ids": [source_id],
                "scope": 1,
                "limit": 5,
                "collapse_variants": true
            }}),
        )
        .unwrap();
        assert_eq!(grouped["groups"][0]["media_type"], 1);
        assert_eq!(grouped["groups"][0]["total"], 2);
        let first = &grouped["groups"][0]["items"][0];
        assert_eq!(first["title"], "Joker");
        assert_eq!(first["variant_count"], 2);
        let channel_id = first["id"].as_i64().unwrap();

        let page = invoke(
            &webview,
            "browse",
            json!({ "request": {
                "source_ids": [source_id],
                "media_types": [1],
                "view": 0,
                "group_id": null,
                "query": "joker",
                "sort": 2,
                "offset": 1,
                "limit": 50,
                "include_total": true,
                "collapse_variants": true
            }}),
        )
        .unwrap();
        assert_eq!(page["total"], 2);
        assert_eq!(page["offset"], 1);
        assert_eq!(page["items"].as_array().unwrap().len(), 1);
        // Optional fields may simply be left out.
        let page = invoke(
            &webview,
            "browse",
            json!({ "request": { "source_ids": [source_id], "media_types": [0] } }),
        )
        .unwrap();
        assert_eq!(page["total"], 5);

        let variants =
            invoke(&webview, "get_variants", json!({ "channelId": channel_id })).unwrap();
        assert_eq!(variants["channel_id"], channel_id);
        assert_eq!(variants["variants"].as_array().unwrap().len(), 2);
        // The snake_case spelling is NOT accepted for a bare argument.
        assert!(
            invoke(
                &webview,
                "get_variants",
                json!({ "channel_id": channel_id })
            )
            .is_err()
        );

        let categories = invoke(
            &webview,
            "list_categories",
            json!({ "request": {
                "source_ids": [source_id],
                "media_type": 1,
                "collapse_variants": false
            }}),
        )
        .unwrap();
        assert!(categories.is_array());

        let events = invoke(
            &webview,
            "list_events",
            json!({ "request": {
                "source_ids": [source_id],
                "states": ["live", "upcoming"],
                "upcoming_hours": 12,
                "family": null,
                "offset": 0,
                "limit": 20,
                "collapse_variants": true
            }}),
        )
        .unwrap();
        assert_eq!(events["total"], 0);
        assert!(events["families"].is_array());
        // Filters and the facets flag travel inside the same request object.
        let filtered = invoke(
            &webview,
            "browse",
            json!({ "request": {
                "source_ids": [source_id],
                "media_types": [1],
                "prefixes": ["FR"],
                "quality": ["4K"],
                "event_states": [],
                "include_facets": true
            }}),
        )
        .unwrap();
        assert_eq!(filtered["total"], 1);
        assert_eq!(filtered["facets"]["has_4k"], true);
        let lettered = invoke(
            &webview,
            "browse",
            json!({ "request": {
                "source_ids": [source_id],
                "media_types": [1],
                "sort": 0,
                "collapse_variants": true,
                "include_letter_offsets": true
            }}),
        )
        .unwrap();
        assert_eq!(lettered["letter_offsets"][0]["letter"], "E");
        assert_eq!(lettered["letter_offsets"][0]["offset"], 0);
        let by_title = invoke(
            &webview,
            "browse",
            json!({ "request": {
                "source_ids": [source_id],
                "media_types": [1],
                "sort": 3,
                "collapse_variants": true,
                "prefixes": ["EN"],
                "include_letter_offsets": true
            }}),
        )
        .unwrap();
        assert_eq!(by_title["letter_offsets"][0]["letter"], "J");
        assert_eq!(by_title["items"][0]["title"], "Joker");

        // Live preferences: a bare struct argument is named after the Rust
        // parameter, `preferences`.
        let stored = invoke(
            &webview,
            "set_live_preferences",
            json!({ "preferences": {
                "preferred_prefixes": ["us"],
                "followed_families": ["NBA GAME"],
                "followed_teams": ["Knicks"]
            }}),
        )
        .unwrap();
        assert_eq!(stored["preferred_prefixes"][0], "US");
        let read = invoke(&webview, "get_live_preferences", json!({})).unwrap();
        assert_eq!(read, stored);
        let personal = invoke(
            &webview,
            "list_events",
            json!({ "request": {
                "source_ids": [source_id],
                "personalise": true,
                "big_events": false,
                "only_preferred": true
            }}),
        )
        .unwrap();
        assert!(personal["items"].is_array());
        let suggestions = invoke(
            &webview,
            "suggest_live_preferences",
            json!({ "request": { "source_ids": [source_id], "country": "en-US" } }),
        )
        .unwrap();
        assert_eq!(suggestions["country_prefixes"][0], "US");
        assert_eq!(suggestions["preferences"]["followed_teams"][0], "Knicks");
        assert!(suggestions["learned"]["teams"].is_array());
        let followable = invoke(
            &webview,
            "list_followable",
            json!({ "request": {
                "source_ids": [source_id],
                "prefixes": ["US"],
                "team_query": "war",
                "limit": 10
            }}),
        )
        .unwrap();
        assert!(followable["prefixes"].is_array() && followable["teams"].is_array());
        // Leave the shared test database without preferences.
        invoke(
            &webview,
            "set_live_preferences",
            json!({ "preferences": {} }),
        )
        .unwrap();

        let status = invoke(&webview, "search_index_status", json!({})).unwrap();
        assert!(status["state"].is_string());
        let home = invoke(&webview, "get_home_rows", json!({})).unwrap();
        assert!(home.is_array());

        // A request that is not nested under `request` is rejected.
        assert!(
            invoke(
                &webview,
                "browse",
                json!({ "source_ids": [source_id], "media_types": [0] })
            )
            .is_err()
        );
    }
}
