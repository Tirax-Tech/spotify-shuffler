# spotify-shuffler

A small Rust daemon that **moves tracks between two Spotify playlists as you listen**.

It polls Spotify for the track you're currently playing. Whenever that track is
being played *from your source playlist*, it:

1. adds the track to your **target** playlist, and
2. removes it from the **source** playlist.

The net effect is a "listen-once" queue: you play songs out of the source
playlist, and they migrate into the target playlist as you go.

## Requirements

- A recent Rust toolchain (the crate uses **edition 2024**, so Rust 1.85+).
- A Spotify account and a registered app in the
  [Spotify Developer Dashboard](https://developer.spotify.com/dashboard).

## Spotify app setup

1. Create an app in the Spotify Developer Dashboard.
2. Copy the **Client ID** and **Client Secret**.
3. Add the following **Redirect URI** to the app settings — it must match exactly:

   ```
   http://127.0.0.1:8888/callback
   ```

   This is used during the browser authorization on first run (see Running
   below). The app requests these scopes: `user-read-currently-playing`, `user-read-playback-state`,
   `playlist-read-private`, `playlist-read-collaborative`,
   `playlist-modify-public`, `playlist-modify-private`.

## Configuration

Configuration lives in `appsettings.toml` at the project root. The build script
copies it next to the compiled binary on every `cargo build`, so it is also
available when you run the binary directly from `target/`.

```toml
[spotify]
client_id = "(FROM SPOTIFY DEVELOPERS CONSOLE)"
client_secret = "(FROM SPOTIFY DEVELOPERS CONSOLE)"
polling_interval = "10s"

[spotify.source_playlist_id]
id = "(FROM SPOTIFY PLAYLIST URL)"
name = "Playlist A"

[spotify.target_playlist_id]
id = "(FROM SPOTIFY PLAYLIST URL)"
name = "Playlist B"
```

| Key | Description |
| --- | --- |
| `client_id` / `client_secret` | From your Spotify app in the Developer Dashboard. |
| `polling_interval` | How often to check the currently-playing track. A duration span such as `"10s"`, `"500ms"`, or `"1m"`. |
| `source_playlist_id.id` | The source playlist ID (see below). Tracks are removed from here. |
| `target_playlist_id.id` | The target playlist ID. Tracks are added here. |
| `*.name` | A human-friendly label used only for log output. |

### Finding a playlist ID

Open the playlist in Spotify, choose **Share → Copy link to playlist**, and take
the ID from the URL:

```
https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M?si=...
                                   └────────── this part ──────────┘
```

(Drop the `?si=...` query string.)

### Environment-specific overrides (optional)

On startup the app reads `appsettings.toml`, then optionally overlays
`appsettings.<environment>.toml`, where `<environment>` comes from the
`RUST_ENVIRONMENT` variable (defaults to `production`). For example, setting
`RUST_ENVIRONMENT=dev` will also load `appsettings.dev.toml` if present. These
environment files are git-ignored, which makes them a convenient place to keep
your real secrets out of source control.

## Running

### 1. Build

```sh
cargo build
```

### 2. Run

Fill in `client_id` and `client_secret` first, then run:

```sh
cargo run
```

On the **first run** (no `token.toml` yet) the app opens your browser to
authorize, captures the redirect on `127.0.0.1:8888`, exchanges the code, and
writes the refresh token to `token.toml` — then continues straight into the
mover. There is no separate setup step or flag.

On later runs it reads `token.toml` and goes straight to work. It logs the
source/target playlists and polling interval, then runs continuously, printing
each track as it plays and reporting when a track is moved. Stop it with
`Ctrl+C`.

For a long-running deployment, build in release mode and run the binary directly
(the config is copied alongside it):

```sh
cargo build --release
./target/release/spotify-shuffler
```

## How it works

- Access tokens are refreshed automatically before they expire. The refresh
  token lives in `token.toml`; if Spotify rotates it, the new value is written
  back there.
- A track is only moved when it is *currently playing* **and** the playback
  context is the configured source playlist — playing the same song from
  elsewhere (an album, another playlist, search) won't move it.
- Podcasts, ads, and a paused/empty player are ignored.

## Notes & caveats

- The refresh token is a long-lived secret stored in `token.toml`, which is
  git-ignored. Don't commit it.
- **Refresh tokens expire ~6 months after you first authorize** (Spotify
  [policy](https://developer.spotify.com/blog/2026-06-18-refresh-token-expiration),
  enforced for existing apps from **2026-07-20**). The lifetime is measured from
  the original authorization and is **not** extended by refreshing. When it
  expires, Spotify returns `invalid_grant`; the app then discards `token.toml`
  and re-opens the browser to sign in again. If you're already signed into
  Spotify it resumes within seconds; it only exits (code `2`) if the re-auth
  gets no response within ~10 minutes.
- Spotify's currently-playing endpoint reflects whichever device is active;
  make sure playback is happening on an account-linked device.