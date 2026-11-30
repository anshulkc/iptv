use crate::log;
use crate::media_type;
use crate::source_type;
use crate::sql;
use crate::sql::insert_season;
use crate::types::Channel;
use crate::types::EPG;
use crate::types::Season;
use crate::types::Source;
use crate::types::XtreamStatus;
use crate::utils::get_local_time;
use crate::utils::get_user_agent_from_source;
use anyhow::anyhow;
use anyhow::{Context, Result};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use chrono::DateTime;
use chrono::Local;
use chrono::NaiveDateTime;
use futures::future::join_all;
use reqwest::Client;
use reqwest::header::USER_AGENT;
use rusqlite::Transaction;
use serde::Deserialize;
use serde::Serialize;
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::LazyLock;
use std::time::Duration;
use tokio::join;
use url::Url;

const GET_LIVE_STREAMS: &str = "get_live_streams";
const GET_VODS: &str = "get_vod_streams";
const GET_SERIES: &str = "get_series";
const GET_SERIES_INFO: &str = "get_series_info";
const GET_SERIES_CATEGORIES: &str = "get_series_categories";
const GET_LIVE_STREAM_CATEGORIES: &str = "get_live_categories";
const GET_VOD_CATEGORIES: &str = "get_vod_categories";
const GET_EPG: &str = "get_simple_data_table";
const LIVE_STREAM_EXTENSION: &str = "ts";
const NO_SEASON_NUMBER: i64 = sql::UNNUMBERED_SEASON;

#[derive(Serialize, Deserialize, Clone, Debug)]
struct XtreamStream {
    #[serde(default)]
    stream_id: serde_json::Value,
    name: Option<String>,
    #[serde(default)]
    category_id: serde_json::Value,
    stream_icon: Option<String>,
    #[serde(default)]
    series_id: serde_json::Value,
    cover: Option<String>,
    container_extension: Option<String>,
    #[serde(default)]
    tv_archive: serde_json::Value,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
struct XtreamSeries {
    seasons: Vec<XtreamSeason>,
    episodes: HashMap<String, Vec<XtreamEpisode>>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct XtreamSeason {
    #[serde(default)]
    season_number: serde_json::Value,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    cover: Option<String>,
    #[serde(default)]
    cover_tmdb: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct XtreamEpisode {
    id: serde_json::Value,
    title: String,
    container_extension: String,
    #[serde(default)]
    episode_num: serde_json::Value,
    #[serde(default)]
    season: serde_json::Value,
    #[serde(default)]
    info: serde_json::Value,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
struct XtreamEpisodeInfo {
    movie_image: Option<String>,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
struct XtreamCategory {
    #[serde(default)]
    category_id: serde_json::Value,
    category_name: String,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
struct XtreamEPG {
    epg_listings: Vec<XtreamEPGItem>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct XtreamEPGItem {
    id: serde_json::Value,
    title: String,
    description: String,
    start_timestamp: serde_json::Value,
    stop_timestamp: serde_json::Value,
    now_playing: u8,
    has_archive: u8,
    start: String,
    end: String,
}

/// How long to wait for the TCP/TLS connection to the provider.
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// How long the provider may stay silent, before the response starts or
/// between two chunks of it. Not a limit on the whole download: large
/// catalogs legitimately take minutes.
pub(crate) const READ_TIMEOUT: Duration = Duration::from_secs(120);

static HTTP_CLIENT: LazyLock<Client> = LazyLock::new(|| {
    Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .build()
        .expect("failed to build the HTTP client")
});

/// Client shared by every playlist/API request, so connections are reused.
/// The user agent differs per source and is set on each request.
pub(crate) fn http_client() -> &'static Client {
    &HTTP_CLIENT
}

fn build_xtream_url(source: &mut Source) -> Result<Url> {
    let mut url = Url::parse(&source.url.clone().context("Missing URL")?)?;
    source.url_origin = Some(
        Url::from_str(&source.url.clone().unwrap())?
            .origin()
            .ascii_serialization(),
    );
    url.query_pairs_mut()
        .append_pair(
            "username",
            &source.username.clone().context("Missing username")?,
        )
        .append_pair(
            "password",
            &source.password.clone().context("Missing password")?,
        );
    Ok(url)
}

/// Result of the two requests (streams and categories) that make up one
/// category of an Xtream source.
struct XtreamBatch {
    media_type: u8,
    label: &'static str,
    data: Result<(Vec<XtreamStream>, Vec<XtreamCategory>)>,
}

pub async fn get_xtream(mut source: Source, wipe: bool) -> Result<()> {
    let url = build_xtream_url(&mut source)?;
    let user_agent = get_user_agent_from_source(&source)?;
    let (live, live_cats, vods, vods_cats, series, series_cats) = join!(
        get_xtream_http_data::<Vec<XtreamStream>>(url.clone(), GET_LIVE_STREAMS, &user_agent),
        get_xtream_http_data::<Vec<XtreamCategory>>(
            url.clone(),
            GET_LIVE_STREAM_CATEGORIES,
            &user_agent
        ),
        get_xtream_http_data::<Vec<XtreamStream>>(url.clone(), GET_VODS, &user_agent),
        get_xtream_http_data::<Vec<XtreamCategory>>(url.clone(), GET_VOD_CATEGORIES, &user_agent),
        get_xtream_http_data::<Vec<XtreamStream>>(url.clone(), GET_SERIES, &user_agent),
        get_xtream_http_data::<Vec<XtreamCategory>>(
            url.clone(),
            GET_SERIES_CATEGORIES,
            &user_agent
        ),
    );
    let batches = vec![
        XtreamBatch {
            media_type: media_type::LIVESTREAM,
            label: "live",
            data: live.and_then(|streams| Ok((streams, live_cats?))),
        },
        XtreamBatch {
            media_type: media_type::MOVIE,
            label: "vods",
            data: vods.and_then(|streams| Ok((streams, vods_cats?))),
        },
        XtreamBatch {
            media_type: media_type::SERIE,
            label: "series",
            data: series.and_then(|streams| Ok((streams, series_cats?))),
        },
    ];
    sql::with_bulk_conn(|conn| {
        let tx = conn.transaction()?;
        // On error the transaction is dropped, which rolls everything back,
        // including any index that was dropped for the bulk load.
        apply_xtream(&tx, &mut source, wipe, batches)?;
        tx.commit()?;
        Ok(())
    })
}

/// Writes the fetched categories inside `tx` and returns how many of them
/// failed.
///
/// A refresh (`wipe`) only replaces the categories that were fetched
/// successfully. A category whose request failed, or that came back empty
/// while the database still has rows for it, keeps its existing rows.
/// Returns an error, without having changed anything worth keeping, when no
/// category could be imported.
fn apply_xtream(
    tx: &Transaction,
    source: &mut Source,
    wipe: bool,
    batches: Vec<XtreamBatch>,
) -> Result<usize> {
    if wipe {
        sql::snapshot_preserve(tx, source.id.context("no source id")?)?;
    } else {
        source.id = Some(sql::create_or_find_source_by_name(tx, source)?);
    }
    let source_id = source.id.context("no source id")?;
    let total = batches.len();
    let mut accepted = Vec::new();
    for batch in batches {
        let (streams, cats) = match batch.data {
            Ok(data) => data,
            Err(e) => {
                log_refresh(format!(
                    "{:?}",
                    e.context(format!("Failed to process {}", batch.label))
                ));
                continue;
            }
        };
        if wipe
            && streams.is_empty()
            && sql::count_channels_by_media_type(tx, source_id, batch.media_type)? > 0
        {
            log_refresh(format!(
                "Provider returned no {} while some exist locally, keeping existing ones",
                batch.label
            ));
            continue;
        }
        accepted.push((batch.media_type, streams, cats));
    }
    let fail_count = total - accepted.len();
    if accepted.is_empty() {
        return Err(anyhow::anyhow!("Too many Xtream requests failed"));
    }
    let incoming: usize = accepted.iter().map(|(_, streams, _)| streams.len()).sum();
    let dropped_indexes = if sql::should_bulk_load(tx, source_id, incoming as u64)? {
        sql::drop_secondary_channel_indexes(tx)?
    } else {
        Vec::new()
    };
    for (media_type, streams, cats) in accepted {
        if wipe {
            sql::wipe_media_type(tx, source_id, media_type)?;
        }
        process_xtream(tx, streams, cats, source, media_type)?;
    }
    sql::recreate_indexes(tx, &dropped_indexes)?;
    if wipe {
        sql::delete_orphan_groups(tx, source_id)?;
        sql::restore_preserve_snapshot(tx, source_id)?;
        crate::history::relink_watch_events(tx, source_id)?;
        crate::downloads::relink_downloads(tx, source_id)?;
    }
    sql::analyze(tx)?;
    Ok(fail_count)
}

/// Logs a refresh problem. Tests print instead, so that they never write into
/// the real application log.
fn log_refresh(message: String) {
    #[cfg(not(test))]
    log::log(message);
    #[cfg(test)]
    eprintln!("{message}");
}

async fn get_xtream_http_data<T>(mut url: Url, action: &str, user_agent: &str) -> Result<T>
where
    T: serde::de::DeserializeOwned,
{
    url.query_pairs_mut().append_pair("action", action);
    let data = http_get(url, user_agent).await?.json::<T>().await;
    // The URL carries the credentials, keep it out of error messages and logs
    Ok(data.map_err(|e| e.without_url())?)
}

/// Sends a GET through the shared client and fails on a non-success status.
pub(crate) async fn http_get(url: Url, user_agent: &str) -> Result<reqwest::Response> {
    let response = http_client()
        .get(url)
        .header(USER_AGENT, user_agent)
        .send()
        .await
        .and_then(|response| response.error_for_status())
        .map_err(|e| e.without_url())?;
    Ok(response)
}

fn process_xtream(
    tx: &Transaction,
    streams: Vec<XtreamStream>,
    cats: Vec<XtreamCategory>,
    source: &Source,
    stream_type: u8,
) -> Result<()> {
    let cats: HashMap<String, String> = cats
        .into_iter()
        .filter_map(|f| {
            let category_id = get_serde_json_string(&f.category_id);
            category_id.map(|cid| (cid, f.category_name))
        })
        .collect();
    let mut groups: HashMap<String, i64> = HashMap::new();
    for live in streams {
        let category_name = get_cat_name(&cats, get_serde_json_string(&live.category_id));
        convert_xtream_live_to_channel(live, &source, stream_type.clone(), category_name)
            .and_then(|mut channel| {
                sql::set_channel_group_id(
                    &mut groups,
                    &mut channel,
                    &tx,
                    source.id.as_ref().unwrap(),
                )
                .unwrap_or_else(|e| log::log(format!("{:?}", e)));
                sql::insert_channel(&tx, channel)?;
                Ok(())
            })
            .unwrap_or_else(|e| log::log(format!("{:?}", e)));
    }
    Ok(())
}

fn get_cat_name(cats: &HashMap<String, String>, category_id: Option<String>) -> Option<String> {
    if category_id.is_none() {
        return None;
    }
    return cats.get(&category_id.unwrap()).map(|t| t.to_string());
}

fn convert_xtream_live_to_channel(
    stream: XtreamStream,
    source: &Source,
    stream_type: u8,
    category_name: Option<String>,
) -> Result<Channel> {
    let stream_id = get_serde_json_u64(&stream.stream_id);
    Ok(Channel {
        id: None,
        group: category_name.map(|x| x.trim().to_string()),
        image: stream
            .stream_icon
            .or(stream.cover)
            .map(|x| x.trim().to_string()),
        media_type: stream_type.clone(),
        name: stream.name.context("No name")?.trim().to_string(),
        source_id: source.id,
        url: if stream_type == media_type::SERIE {
            get_serde_json_string(&stream.series_id)
        } else {
            Some(get_url(
                stream_id.context("missing stream id")?.to_string(),
                source,
                stream_type,
                stream.container_extension,
            )?)
        },
        stream_id,
        favorite: false,
        group_id: None,
        series_id: None,
        tv_archive: get_serde_json_u64(&stream.tv_archive).map(|x| x == 1),
        season_id: None,
        episode_num: None,
        hidden: Some(false),
        season_number: None,
    })
}

fn get_url(
    stream_id: String,
    source: &Source,
    stream_type: u8,
    extension: Option<String>,
) -> Result<String> {
    Ok(format!(
        "{}/{}/{}/{}/{}.{}",
        source.url_origin.clone().unwrap(),
        get_media_type_string(stream_type)?,
        source.username.clone().unwrap(),
        source.password.clone().unwrap(),
        stream_id,
        extension.unwrap_or(LIVE_STREAM_EXTENSION.to_string())
    ))
}

fn get_media_type_string(stream_type: u8) -> Result<String> {
    match stream_type {
        media_type::LIVESTREAM => Ok("live".to_string()),
        media_type::MOVIE => Ok("movie".to_string()),
        media_type::SERIE => Ok("series".to_string()),
        _ => Err(anyhow!("Invalid stream_type")),
    }
}

pub async fn get_episodes(channel: Channel) -> Result<()> {
    let series_id = channel.url.context("no url")?.parse()?;
    if sql::series_has_episodes(series_id, channel.source_id.context("no source id")?)
        .unwrap_or_else(|e| {
            log::log(format!("{:?}", e));
            return false;
        })
    {
        return Ok(());
    }
    let mut source = sql::get_source_from_id(channel.source_id.context("no source id")?)?;
    let mut url = build_xtream_url(&mut source)?;
    let user_agent = get_user_agent_from_source(&source)?;
    url.query_pairs_mut()
        .append_pair("series_id", &series_id.to_string());
    let mut series =
        get_xtream_http_data::<XtreamSeries>(url, GET_SERIES_INFO, &user_agent).await?;
    let mut episodes: Vec<XtreamEpisode> = series
        .episodes
        .into_values()
        .flat_map(|episode| episode)
        .collect();
    series
        .seasons
        .sort_by_key(|f| get_serde_json_i64(&f.season_number));
    let seasons: HashMap<i64, XtreamSeason> = series
        .seasons
        .iter()
        .filter_map(|x| get_serde_json_i64(&x.season_number).map(|y| (y, x.clone())))
        .collect();
    episodes.sort_by(|a, b| {
        get_serde_json_u64(&a.season)
            .cmp(&get_serde_json_u64(&b.season))
            .then_with(|| {
                get_serde_json_u64(&a.episode_num).cmp(&get_serde_json_u64(&b.episode_num))
            })
    });
    insert_episodes(&source, seasons, episodes, series_id, channel.image)?;
    Ok(())
}

fn insert_episodes(
    source: &Source,
    seasons: HashMap<i64, XtreamSeason>,
    episodes: Vec<XtreamEpisode>,
    series_id: u64,
    default_season_image: Option<String>,
) -> Result<()> {
    let mut seasons_db: HashMap<i64, i64> = HashMap::new();
    sql::do_tx(|tx| {
        for episode in episodes {
            match insert_episode(
                episode.clone(),
                source,
                tx,
                &mut seasons_db,
                &seasons,
                series_id,
                default_season_image.clone(),
            )
            .with_context(|| format!("Failed to insert episode {:?}", episode))
            {
                Ok(_) => (),
                Err(e) => {
                    log::log(format!("{:?}", e));
                    continue;
                }
            }
        }
        // The episode rows are new: point this series' downloads at them.
        if let (Some(source_id), Ok(series_id)) = (source.id, i64::try_from(series_id)) {
            crate::downloads::relink_series(tx, source_id, series_id)?;
        }
        Ok(())
    })
}

fn insert_episode(
    episode: XtreamEpisode,
    source: &Source,
    tx: &Transaction,
    seasons_db: &mut HashMap<i64, i64>,
    seasons: &HashMap<i64, XtreamSeason>,
    series_id: u64,
    default_season_image: Option<String>,
) -> Result<()> {
    let season_number = get_serde_json_i64(&episode.season).unwrap_or(NO_SEASON_NUMBER);
    let season_id = seasons_db.get(&season_number);
    let season_id: i64 = match season_id {
        Some(s) => s.clone(),
        None => {
            let season = seasons
                .get(&season_number)
                .and_then(|f| {
                    xtream_season_to_season(f.clone(), source.id.unwrap(), series_id)
                        .with_context(|| "Failed to convert XtreamSeason to Season")
                        .inspect_err(|e| log::log(format!("{}", e)))
                        .ok()
                })
                .unwrap_or_else(|| {
                    create_makeshift_season(
                        season_number,
                        series_id,
                        source.id.unwrap(),
                        default_season_image,
                    )
                });
            let id = insert_season(tx, season)?;
            seasons_db.insert(season_number, id);
            id
        }
    };
    let episode = episode_to_channel(episode, &source, series_id, season_id)?;
    sql::insert_channel(&tx, episode)?;
    Ok(())
}

fn create_makeshift_season(
    number: i64,
    series_id: u64,
    source_id: i64,
    image: Option<String>,
) -> Season {
    Season {
        name: match number == NO_SEASON_NUMBER {
            true => "Uncategorized".to_string(),
            false => format!("Season {number}"),
        },
        series_id,
        season_number: number,
        source_id,
        image,
        ..Default::default()
    }
}

fn get_serde_json_string(value: &serde_json::Value) -> Option<String> {
    value
        .as_str()
        .map(|cid| cid.to_string())
        .or_else(|| value.as_u64().map(|cid| cid.to_string()))
        .map(|cid| cid.trim().to_string())
}

fn get_serde_json_u64(value: &serde_json::Value) -> Option<u64> {
    value
        .as_str()
        .and_then(|val| val.trim().parse::<u64>().ok())
        .or_else(|| value.as_u64())
}

fn get_serde_json_i64(value: &serde_json::Value) -> Option<i64> {
    value
        .as_str()
        .and_then(|val| val.trim().parse::<i64>().ok())
        .or_else(|| value.as_i64())
}

fn xtream_season_to_season(season: XtreamSeason, source_id: i64, series_id: u64) -> Result<Season> {
    let season_number = get_serde_json_i64(&season.season_number).context("no season number")?;
    Ok(Season {
        season_number,
        series_id,
        source_id,
        image: season.cover_tmdb.or(season.cover).or(season.overview),
        name: format!("Season {season_number}"),
        ..Default::default()
    })
}

fn episode_to_channel(
    episode: XtreamEpisode,
    source: &Source,
    series_id: u64,
    season_id: i64,
) -> Result<Channel> {
    Ok(Channel {
        id: None,
        group: None,
        image: serde_json::from_value::<XtreamEpisodeInfo>(episode.info)
            .map(|e| e.movie_image)
            .unwrap_or_default(),
        media_type: media_type::MOVIE,
        name: episode.title.trim().to_string(),
        source_id: source.id,
        url: Some(get_url(
            get_serde_json_string(&episode.id).context("no id")?,
            &source,
            media_type::SERIE,
            Some(episode.container_extension),
        )?),
        series_id: Some(series_id),
        episode_num: get_serde_json_i64(&episode.episode_num),
        season_id: Some(season_id),
        stream_id: None,
        group_id: None,
        favorite: false,
        tv_archive: None,
        hidden: Some(false),
        season_number: None,
    })
}

pub async fn get_epg(channel: Channel) -> Result<Vec<EPG>> {
    let mut source = sql::get_source_from_id(channel.source_id.context("no source id")?)?;
    let mut url = build_xtream_url(&mut source)?;
    let user_agent = get_user_agent_from_source(&source)?;
    let stream_id = channel.stream_id.context("No stream id")?.to_string();
    url.query_pairs_mut().append_pair("stream_id", &stream_id);
    let epg: XtreamEPG = get_xtream_http_data(url, GET_EPG, &user_agent).await?;
    let url = get_timeshift_url_base(&source)?;
    let current_time = Local::now();
    let mut otv_epgs = Vec::new();
    for item in epg.epg_listings {
        let item = xtream_epg_to_epg(item, &url, &stream_id)?;
        if is_valid_epg(&item, &current_time)? {
            otv_epgs.push(item);
        }
    }
    Ok(otv_epgs)
}

fn is_valid_epg(epg: &EPG, now: &DateTime<Local>) -> Result<bool> {
    let epg_start_local = crate::utils::get_local_time(epg.start_timestamp)?;
    if epg_start_local < *now && !epg.has_archive && !epg.now_playing {
        return Ok(false);
    }
    Ok(true)
}

fn xtream_epg_to_epg(epg: XtreamEPGItem, url: &Url, stream_id: &str) -> Result<EPG> {
    let start_timestamp =
        get_serde_json_i64(&epg.start_timestamp).context("no valid start timestamp")?;
    Ok(EPG {
        epg_id: get_serde_json_string(&epg.id).context("no epg id")?,
        title: String::from_utf8(BASE64_STANDARD.decode(&epg.title)?)?,
        description: String::from_utf8(BASE64_STANDARD.decode(&epg.description)?)?,
        start_time: get_local_time(start_timestamp)?
            .format("%B %d, %H:%M")
            .to_string(),
        end_time: get_local_time(
            get_serde_json_i64(&epg.stop_timestamp).context("no valid end timestamp")?,
        )?
        .format("%B %d, %H:%M")
        .to_string(),
        start_timestamp,
        timeshift_url: if epg.has_archive == 1 {
            Some(get_timeshift_url(
                url.clone(),
                epg.start,
                epg.end,
                stream_id,
            )?)
        } else {
            None
        },
        has_archive: epg.has_archive == 1,
        now_playing: epg.now_playing == 1,
    })
}

fn get_timeshift_url_base(source: &Source) -> Result<Url> {
    let mut url = Url::parse(source.url_origin.as_ref().context("no origin")?)?;
    url.path_segments_mut()
        .map_err(|_| anyhow::anyhow!("Can't mutate url"))?
        .extend(&["streaming", "timeshift.php"]);
    url.query_pairs_mut()
        .append_pair("username", source.username.as_ref().context("no username")?)
        .append_pair("password", source.password.as_ref().context("no password")?);
    Ok(url)
}

fn get_timeshift_url(mut url: Url, start: String, end: String, stream_id: &str) -> Result<String> {
    let start = NaiveDateTime::parse_from_str(&start, "%Y-%m-%d %H:%M:%S")?;
    let duration = NaiveDateTime::parse_from_str(&end, "%Y-%m-%d %H:%M:%S")?
        .signed_duration_since(start)
        .num_minutes()
        .to_string();
    let start = start.format("%Y-%m-%d:%H-%M").to_string();
    url.query_pairs_mut()
        .append_pair("stream", stream_id)
        .append_pair("start", &start)
        .append_pair("duration", &duration);
    Ok(url.to_string())
}

async fn get_status(source: &mut Source) -> Result<(i64, XtreamStatus)> {
    let url = build_xtream_url(source)?;
    let user_agent = get_user_agent_from_source(&source)?;
    let data = http_get(url, &user_agent)
        .await?
        .json::<XtreamStatus>()
        .await
        .map_err(|e| e.without_url())?;
    Ok((source.id.context("no id")?, data))
}

pub async fn get_all_expiries() -> Result<HashMap<i64, i64>> {
    let mut sources = sql::get_sources_by_type(source_type::XTREAM)?;
    let to_await = sources.iter_mut().map(|source| get_status(source));
    let results: Vec<std::result::Result<(i64, XtreamStatus), anyhow::Error>> =
        join_all(to_await).await;
    let statuses: HashMap<i64, i64> = results
        .into_iter()
        .flatten()
        .filter_map(|(id, status)| {
            let exp_date = get_serde_json_i64(&status.user_info.exp_date)?;
            Some((id, exp_date))
        })
        .collect();
    Ok(statuses)
}

#[cfg(test)]
mod test_xtream {
    use super::*;
    use rusqlite::Connection;

    fn source() -> Source {
        Source {
            id: None,
            name: "test".to_string(),
            url: Some("http://provider.invalid/player_api.php".to_string()),
            url_origin: Some("http://provider.invalid".to_string()),
            username: Some("user".to_string()),
            password: Some("pass".to_string()),
            source_type: source_type::XTREAM,
            use_tvg_id: None,
            enabled: true,
            user_agent: None,
            max_streams: None,
            stream_user_agent: None,
            last_updated: None,
        }
    }

    fn streams(ids: &[u64], prefix: &str) -> Vec<XtreamStream> {
        ids.iter()
            .map(|id| {
                serde_json::from_value(serde_json::json!({
                    "stream_id": id,
                    "series_id": id,
                    "name": format!("{prefix} {id}"),
                    "category_id": "1",
                    "container_extension": "mkv",
                }))
                .unwrap()
            })
            .collect()
    }

    fn cats() -> Vec<XtreamCategory> {
        vec![
            serde_json::from_value(serde_json::json!({
                "category_id": "1",
                "category_name": "Group",
            }))
            .unwrap(),
        ]
    }

    fn ok(media_type: u8, ids: &[u64], prefix: &str) -> XtreamBatch {
        XtreamBatch {
            media_type,
            label: "ok",
            data: Ok((streams(ids, prefix), cats())),
        }
    }

    fn failed(media_type: u8) -> XtreamBatch {
        XtreamBatch {
            media_type,
            label: "failed",
            data: Err(anyhow!("request failed")),
        }
    }

    fn names(conn: &Connection, media_type: u8) -> Vec<String> {
        conn.prepare("SELECT name FROM channels WHERE media_type = ? ORDER BY name")
            .unwrap()
            .query_map([media_type], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect()
    }

    /// Imports a full catalog (2 live, 2 movies, 2 series) and returns the source.
    fn first_import(conn: &mut Connection) -> Source {
        let mut source = source();
        let tx = conn.transaction().unwrap();
        let failed = apply_xtream(
            &tx,
            &mut source,
            false,
            vec![
                ok(media_type::LIVESTREAM, &[1, 2], "Live"),
                ok(media_type::MOVIE, &[1, 2], "Movie"),
                ok(media_type::SERIE, &[1, 2], "Serie"),
            ],
        )
        .unwrap();
        tx.commit().unwrap();
        assert_eq!(failed, 0);
        source
    }

    #[test]
    fn refresh_keeps_category_whose_request_failed() {
        let mut conn = sql::create_test_db();
        let mut source = first_import(&mut conn);
        let tx = conn.transaction().unwrap();
        let failed = apply_xtream(
            &tx,
            &mut source,
            true,
            vec![
                ok(media_type::LIVESTREAM, &[2, 3], "Live"),
                failed(media_type::MOVIE),
                ok(media_type::SERIE, &[1], "Serie"),
            ],
        )
        .unwrap();
        tx.commit().unwrap();
        assert_eq!(failed, 1);
        assert_eq!(names(&conn, media_type::LIVESTREAM), ["Live 2", "Live 3"]);
        assert_eq!(names(&conn, media_type::MOVIE), ["Movie 1", "Movie 2"]);
        assert_eq!(names(&conn, media_type::SERIE), ["Serie 1"]);
    }

    #[test]
    fn refresh_keeps_category_that_came_back_empty() {
        let mut conn = sql::create_test_db();
        let mut source = first_import(&mut conn);
        let tx = conn.transaction().unwrap();
        let failed = apply_xtream(
            &tx,
            &mut source,
            true,
            vec![
                ok(media_type::LIVESTREAM, &[], "Live"),
                ok(media_type::MOVIE, &[5], "Movie"),
                ok(media_type::SERIE, &[1, 2], "Serie"),
            ],
        )
        .unwrap();
        tx.commit().unwrap();
        assert_eq!(failed, 1);
        assert_eq!(names(&conn, media_type::LIVESTREAM), ["Live 1", "Live 2"]);
        assert_eq!(names(&conn, media_type::MOVIE), ["Movie 5"]);
    }

    #[test]
    fn refresh_changes_nothing_when_every_request_failed() {
        let mut conn = sql::create_test_db();
        let mut source = first_import(&mut conn);
        {
            let tx = conn.transaction().unwrap();
            let result = apply_xtream(
                &tx,
                &mut source,
                true,
                vec![
                    failed(media_type::LIVESTREAM),
                    failed(media_type::MOVIE),
                    failed(media_type::SERIE),
                ],
            );
            assert!(result.is_err());
            // dropped without commit, as get_xtream does on error
        }
        assert_eq!(names(&conn, media_type::LIVESTREAM), ["Live 1", "Live 2"]);
        assert_eq!(names(&conn, media_type::MOVIE), ["Movie 1", "Movie 2"]);
        assert_eq!(names(&conn, media_type::SERIE), ["Serie 1", "Serie 2"]);
    }

    #[test]
    fn refresh_replaces_everything_and_drops_unused_groups() {
        let mut conn = sql::create_test_db();
        let mut source = first_import(&mut conn);
        let tx = conn.transaction().unwrap();
        let mut movies = ok(media_type::MOVIE, &[9], "Movie");
        if let Ok((_, cats)) = &mut movies.data {
            cats[0].category_name = "Other group".to_string();
        }
        apply_xtream(
            &tx,
            &mut source,
            true,
            vec![
                ok(media_type::LIVESTREAM, &[1], "Live"),
                movies,
                failed(media_type::SERIE),
            ],
        )
        .unwrap();
        tx.commit().unwrap();
        assert_eq!(names(&conn, media_type::MOVIE), ["Movie 9"]);
        let groups: Vec<String> = conn
            .prepare("SELECT name FROM groups ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(groups, ["Group", "Other group"]);
        let dangling: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM channels WHERE group_id NOT IN (SELECT id FROM groups)",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(dangling, 0);
    }

    #[test]
    fn refresh_keeps_favorites_by_stream_id() {
        let mut conn = sql::create_test_db();
        let mut source = first_import(&mut conn);
        conn.execute(
            "UPDATE channels SET favorite = 1 WHERE media_type = 0 AND stream_id = 2",
            [],
        )
        .unwrap();
        let tx = conn.transaction().unwrap();
        apply_xtream(
            &tx,
            &mut source,
            true,
            vec![
                // stream 2 was renamed by the provider
                ok(media_type::LIVESTREAM, &[1, 2], "Renamed"),
                ok(media_type::MOVIE, &[1, 2], "Movie"),
                failed(media_type::SERIE),
            ],
        )
        .unwrap();
        tx.commit().unwrap();
        let favorites: Vec<String> = conn
            .prepare("SELECT name FROM channels WHERE favorite = 1")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(favorites, ["Renamed 2"]);
    }

    #[test]
    fn first_import_succeeds_with_a_failed_category() {
        let mut conn = sql::create_test_db();
        let mut source = source();
        let tx = conn.transaction().unwrap();
        let failed = apply_xtream(
            &tx,
            &mut source,
            false,
            vec![
                ok(media_type::LIVESTREAM, &[1], "Live"),
                failed(media_type::MOVIE),
                failed(media_type::SERIE),
            ],
        )
        .unwrap();
        tx.commit().unwrap();
        assert_eq!(failed, 2);
        assert_eq!(names(&conn, media_type::LIVESTREAM), ["Live 1"]);
    }

    /// Serves one canned HTTP response on a loopback port and returns the
    /// request it received.
    async fn serve_once(response: Vec<u8>) -> (Url, tokio::task::JoinHandle<String>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = Url::parse(&format!(
            "http://{}/player_api.php",
            listener.local_addr().unwrap()
        ))
        .unwrap();
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 1024];
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = socket.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..n]);
            }
            socket.write_all(&response).await.unwrap();
            socket.shutdown().await.unwrap();
            String::from_utf8_lossy(&request).to_lowercase()
        });
        (url, handle)
    }

    #[tokio::test]
    async fn requests_ask_for_and_decode_compressed_responses() {
        // gzip of [{"category_id":"1","category_name":"Group"}]
        const GZIP_BODY: [u8; 55] = [
            31, 139, 8, 0, 0, 0, 0, 0, 0, 255, 139, 174, 86, 74, 78, 44, 73, 77, 207, 47, 170, 140,
            207, 76, 81, 178, 82, 50, 84, 210, 65, 136, 228, 37, 230, 166, 2, 197, 220, 139, 242,
            75, 11, 148, 106, 99, 1, 53, 246, 169, 108, 45, 0, 0, 0,
        ];
        let mut response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-encoding: gzip\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            GZIP_BODY.len()
        )
        .into_bytes();
        response.extend_from_slice(&GZIP_BODY);
        let (url, server) = serve_once(response).await;
        let cats: Vec<XtreamCategory> =
            get_xtream_http_data(url, GET_LIVE_STREAM_CATEGORIES, "Test Agent")
                .await
                .unwrap();
        assert_eq!(cats[0].category_name, "Group");
        let request = server.await.unwrap();
        let accept_encoding = request
            .lines()
            .find(|l| l.starts_with("accept-encoding:"))
            .expect("no accept-encoding header");
        for encoding in ["gzip", "br", "deflate"] {
            assert!(accept_encoding.contains(encoding), "{accept_encoding}");
        }
        assert!(request.contains("user-agent: test agent"));
        assert!(request.contains("action=get_live_categories"));
    }

    #[tokio::test]
    async fn error_status_is_an_error_without_the_url() {
        let response =
            b"HTTP/1.1 503 Service Unavailable\r\ncontent-length: 2\r\nconnection: close\r\n\r\n[]"
                .to_vec();
        let (mut url, server) = serve_once(response).await;
        url.query_pairs_mut()
            .append_pair("username", "secret-user")
            .append_pair("password", "secret-pass");
        let result =
            get_xtream_http_data::<Vec<XtreamCategory>>(url, GET_LIVE_STREAM_CATEGORIES, "Test")
                .await;
        server.await.unwrap();
        let error = format!("{:?}", result.unwrap_err());
        assert!(error.contains("503"), "{error}");
        assert!(!error.contains("secret"), "{error}");
    }
}
