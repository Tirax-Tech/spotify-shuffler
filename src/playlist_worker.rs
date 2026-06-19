use crate::configuration;
use crate::oauth::Authenticator;
use anyhow::{Context, ensure};
use const_format::concatcp;
use jiff::Zoned;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::Write;
use std::time::Duration;

const BASE_URL: &str = "https://api.spotify.com/v1";
const GET_CURRENTLY_PLAYING: &str = concatcp!(BASE_URL, "/me/player/currently-playing");

#[derive(Debug, Deserialize)]
#[allow(unused)]
struct ArtistObject {
    pub name: String,
}

#[derive(Debug, Deserialize)]
#[allow(unused)]
struct TrackObject {
    pub id: String,
    pub uri: String,
    pub name: String,
    pub artists: Vec<ArtistObject>,
    pub duration_ms: u32,
}

impl TrackObject {
    pub fn display_name(&self) -> String {
        if self.artists.is_empty() {
            return self.name.clone();
        }
        let mut result = String::with_capacity(self.artists.len() * 20 + self.name.len());
        for i in 0..self.artists.len() {
            let a = &self.artists[i];
            result.push_str(&a.name);
            if i < self.artists.len() - 1 {
                result.push_str(", ");
            }
        }
        result.push_str(" - ");
        result.push_str(&self.name);
        result
    }
}

#[derive(Debug, Deserialize)]
#[allow(unused)]
struct ContextObject {
    pub r#type: Option<String>,
    pub uri: Option<String>,
    pub href: Option<String>,
}

// -------------------- GET PLAYLIST --------------------
#[derive(Debug, Deserialize)]
#[allow(unused)]
struct CurrentlyPlayingResponse {
    pub is_playing: bool,
    pub item: Option<TrackObject>,
    pub context: Option<ContextObject>,
    pub progress_ms: Option<u32>,
    pub currently_playing_type: Option<String>,
}

async fn get_currently_playing(http: &reqwest::Client, auth: &mut Authenticator) -> anyhow::Result<Option<CurrentlyPlayingResponse>> {
    let http = http.clone();
    let token = auth.get_access_token().await?;
    let response = http
        .get(GET_CURRENTLY_PLAYING)
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .context("Get playing list")?;
    if response.status() == 204 {
        return Ok(None);
    }
    ensure!(response.status().is_success(), "Unexpected response status: {}", response.status());
    response.json().await.context("Parse currently playing response")
}

// -------------------- ADD TRACK --------------------
#[derive(Deserialize)]
struct SnapshotResponse {
    pub snapshot_id: String,
}

async fn add_track_to_playlist(playlist_id: &str, track_uri: &str, http: &reqwest::Client, auth: &mut Authenticator) -> anyhow::Result<String> {
    let http = http.clone();
    let token = auth.get_access_token().await?;

    let response = http
        .post(format!("{BASE_URL}/playlists/{playlist_id}/tracks"))
        .header("Authorization", format!("Bearer {token}"))
        .json(&serde_json::json!({
            "uris": [track_uri]
        }))
        .send()
        .await
        .context("Add track to playlist")?;
    ensure!(response.status().is_success(), "Unexpected response status: {}", response.status());
    let result = response.json::<SnapshotResponse>().await?;
    Ok(result.snapshot_id)
}

// -------------------- REMOVE TRACK --------------------
async fn remove_track_from_playlist(playlist_id: &str, track_uri: &str, http: &reqwest::Client, auth: &mut Authenticator) -> anyhow::Result<String> {
    let http = http.clone();
    let token = auth.get_access_token().await?;

    #[derive(Serialize)]
    struct TrackUri<'a> {
        uri: &'a str,
    }

    let response = http
        .delete(format!("{BASE_URL}/playlists/{playlist_id}/tracks"))
        .header("Authorization", format!("Bearer {token}"))
        .json(&serde_json::json!({
            "tracks": [TrackUri { uri: track_uri }]
        }))
        .send()
        .await
        .context("Delete track to playlist")?;

    ensure!(response.status().is_success(), "Unexpected response status: {}", response.status());
    let result = response.json::<SnapshotResponse>().await?;
    Ok(result.snapshot_id)
}

// -------------------- CHECK TRACK --------------------
#[derive(Deserialize)]
struct PlaylistShortTrackObject {
    id: String,
}

#[derive(Deserialize)]
#[allow(unused)]
struct PlaylistTrackItem {
    track: Option<PlaylistShortTrackObject>,
    added_at: Option<String>,
}

#[derive(Deserialize)]
#[allow(unused)]
struct PlaylistTracksResponse {
    items: Option<Vec<PlaylistTrackItem>>,
    next: Option<String>,
    total: u32,
}

#[allow(unused)]
struct Playlist {
    id: String,
    track_ids: Vec<String>,
}

async fn get_tracks_in_playlist(playlist_id: &str, http: &reqwest::Client, auth: &mut Authenticator) -> anyhow::Result<Playlist> {
    let http = http.clone();

    let token = auth.get_access_token().await?;
    let auth_value = format!("Bearer {token}");
    let mut url = format!("{BASE_URL}/playlists/{playlist_id}/tracks?fields=items(track(id)),next,total&limit=100");

    let mut track_ids = Vec::new();
    while !url.is_empty() {
        let response = http.get(&url).header("Authorization", &auth_value).send().await.context("HTTP get tracks")?;
        if !response.status().is_success() {
            panic!("Failed to fetch playlist tracks: {}", response.status())
        }
        let page = response.json::<PlaylistTracksResponse>().await.context("Parse playlist tracks response")?;
        track_ids.extend(page.items.unwrap_or_default().into_iter().filter_map(|item| item.track.map(|track| track.id)));
        url = page.next.unwrap_or_default();
    }
    Ok(Playlist {
        id: playlist_id.to_string(),
        track_ids,
    })
}

// -------------------- POLLING --------------------
static PROCESSING_CURSORS: &str = r#"-\|/"#;

struct PollPlaylist {
    uri: String,
    tracks: HashSet<String>,
}

impl PollPlaylist {
    fn make_uri(id: &String) -> String {
        format!("spotify:playlist:{id}")
    }
}

struct PollContext {
    last_logged_track_uri: Option<String>,
    auth: Authenticator,
    http: reqwest::Client,

    cursor_shape: u8,

    source: PollPlaylist,
    target: PollPlaylist,
}

impl PollContext {
    fn swap(&mut self) {
        self.last_logged_track_uri = None;
        std::mem::swap(&mut self.source, &mut self.target);
    }
}

async fn poll(config: &configuration::SpotifyConfig, ctx: &mut PollContext) -> anyhow::Result<()> {
    let cursor = PROCESSING_CURSORS.chars().cycle().nth(ctx.cursor_shape as usize).unwrap();
    ctx.cursor_shape = (ctx.cursor_shape + 1) % PROCESSING_CURSORS.len() as u8;
    print!("{cursor}\x08");
    std::io::stdout().flush()?;

    let playing = get_currently_playing(&ctx.http, &mut ctx.auth).await?;

    let Some(playing) = playing.filter(|p| p.is_playing && p.currently_playing_type.as_deref() == Some("track") && p.item.is_some()) else {
        // Nothing playing or it's a podcast/ad
        ctx.last_logged_track_uri = None;
        return Ok(());
    };

    let track = playing.item.unwrap();

    if ctx.last_logged_track_uri.as_deref() == Some(&track.uri) {
        // same song
        return Ok(());
    }

    ctx.last_logged_track_uri = Some(track.uri.clone());
    println!("{}: Now playing: {}", Zoned::now(), track.display_name());

    if playing
        .context
        .as_ref()
        .map(|c| c.r#type.as_deref() != Some("playlist") || c.uri.as_deref() != Some(&ctx.source.uri))
        .unwrap_or(false)
    {
        // not in the source playlist
        return Ok(());
    }

    // We cannot remove the last track from the source playlist. Just reverse.
    if ctx.source.tracks.len() == 1 {
        ctx.swap();
        println!("!!!!!!!!!!!!!!!!!!!! REVERSED !!!!!!!!!!!!!!!!!!!!")
    } else {
        if !ctx.target.tracks.contains(&track.id) {
            let add_snapshot = add_track_to_playlist(&config.target_playlist_id.id, &track.uri, &ctx.http, &mut ctx.auth).await?;
            println!("\tAdded track to '{}' with snapshot ID: {}", config.target_playlist_id.name, add_snapshot);
            ctx.target.tracks.insert(track.id.clone());
        }

        if ctx.source.tracks.contains(&track.id) {
            let remove_snapshot = remove_track_from_playlist(&config.source_playlist_id.id, &track.uri, &ctx.http, &mut ctx.auth).await?;
            println!(
                "\tRemoved track from '{}' with snapshot ID: {}",
                config.source_playlist_id.name, remove_snapshot
            );
            ctx.source.tracks.remove(&track.id);
        }
    }

    Ok(())
}

/// On an expired refresh token, discard it and re-run authorization in-process.
/// Returns `true` if re-auth succeeded (caller should retry/continue), `false`
/// for non-expiry errors (caller handles). Exits the process if re-auth fails
/// or times out.
async fn recover_or_continue(e: &anyhow::Error, config: &configuration::SpotifyConfig, auth: &mut Authenticator) -> bool {
    if e.downcast_ref::<crate::oauth::RefreshTokenExpired>().is_none() {
        return false;
    }
    println!("\n{}: Refresh token expired — re-authorizing...", Zoned::now());
    crate::token_store::clear();
    match crate::spotify_setup::run(&config.client_id, &config.client_secret).await {
        Ok(new_token) => {
            if let Err(save_err) = crate::token_store::save(&new_token) {
                println!("Warning: failed to persist new refresh token: {save_err}");
            }
            auth.set_refresh_token(new_token);
            println!("{}: Re-authorized — resuming.", Zoned::now());
            true
        }
        Err(err) => {
            println!("{}: Re-authorization failed: {err}. Exiting.", Zoned::now());
            std::process::exit(2);
        }
    }
}

/// Read a playlist's track ids, recovering if the token expired mid-startup.
async fn read_playlist_tracks(
    name: &str,
    id: &str,
    http: &reqwest::Client,
    auth: &mut Authenticator,
    config: &configuration::SpotifyConfig,
) -> HashSet<String> {
    loop {
        match get_tracks_in_playlist(id, http, auth).await {
            Ok(playlist) => return playlist.track_ids.into_iter().collect(),
            Err(e) => {
                if recover_or_continue(&e, config, auth).await {
                    continue;
                }
                panic!("Failed to read playlist '{name}': {e}");
            }
        }
    }
}

pub async fn run(config: configuration::Config, refresh_token: String) {
    println!(
        "{}: Playlist mover started. Source: {}, Target: {}, Poll: {}",
        Zoned::now(),
        config.spotify.source_playlist_id.name,
        config.spotify.target_playlist_id.name,
        config.spotify.polling_interval
    );

    let period = Duration::try_from(config.spotify.polling_interval).unwrap();
    let mut timer = tokio::time::interval(period);
    let http = reqwest::Client::new();
    let mut auth = Authenticator::for_spotify(http.clone(), &config.spotify, refresh_token).unwrap();

    println!("\tReading playlist tracks...");

    let source = &config.spotify.source_playlist_id;
    let target = &config.spotify.target_playlist_id;
    let source_tracks = read_playlist_tracks(&source.name, &source.id, &http, &mut auth, &config.spotify).await;
    let target_tracks = read_playlist_tracks(&target.name, &target.id, &http, &mut auth, &config.spotify).await;

    let mut ctx = PollContext {
        last_logged_track_uri: None,
        auth,
        http,
        cursor_shape: 0,
        source: PollPlaylist {
            uri: PollPlaylist::make_uri(&config.spotify.source_playlist_id.id),
            tracks: source_tracks,
        },
        target: PollPlaylist {
            uri: PollPlaylist::make_uri(&config.spotify.target_playlist_id.id),
            tracks: target_tracks,
        },
    };

    println!("\tSource '{}' has {} tracks", config.spotify.source_playlist_id.name, ctx.source.tracks.len());
    println!("\tTarget '{}' has {} tracks", config.spotify.target_playlist_id.name, ctx.target.tracks.len());

    loop {
        timer.tick().await;

        if let Err(e) = poll(&config.spotify, &mut ctx).await {
            if !recover_or_continue(&e, &config.spotify, &mut ctx.auth).await {
                println!("failed: {e}");
            }
        }
    }
}
