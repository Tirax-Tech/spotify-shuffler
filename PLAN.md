# Plan — Handle Refresh Token Expiration

## Why

Spotify now expires refresh tokens **6 months after the user's original
authorization** (not the last refresh).
[Announcement, 2026-06-18](https://developer.spotify.com/blog/2026-06-18-refresh-token-expiration);
enforcement for this existing app starts **2026-07-20**.

When a token expires, `POST /api/token` returns a 4xx with
`{"error":"invalid_grant"}`. Required behavior: discard the token and have the
user sign in again — do **not** retry.

Today the app does the opposite: any refresh failure is caught and retried every
poll forever, and the refresh token lives read-only in `appsettings*.toml` with
no write-back.

Re-auth must be an interactive browser sign-in: the app needs a user-scoped
token (it reads player state and edits playlists), so the non-interactive Client
Credentials flow can't work.

## Decisions

1. **`token.toml` is the sole source of the refresh token.** Remove
   `refresh_token` from `appsettings*.toml`.
2. **Setup is automatic — no `--setup` flag.** On startup, if `token.toml` is
   missing, run the browser auth flow, write `token.toml`, then continue into
   the poll loop.
3. **On expiry (`invalid_grant`): discard `token.toml` and re-run the browser
   authorization in-process,** then resume the poll loop. The wait for the
   redirect times out after **10 minutes**; on timeout or failure the program
   exits (code 2).
4. Transient failures (network, 5xx, 429) keep their current behavior — log and
   retry next poll.

## Approach (by area)

- **`oauth.rs`** — parse the token-error body; treat `invalid_grant` as a
  distinct "refresh token expired" error, separate from transient failures.
- **`token_store.rs` (new) + `main.rs` + `spotify_setup.rs` + `configuration.rs`**
  — read/write `token.toml`; auto-setup on startup; `spotify_setup` returns the
  token instead of printing it; drop the `--setup` flag and the `refresh_token`
  config field.
- **`playlist_worker.rs`** — on the expired-token error, delete `token.toml`
  and re-run authorization in-process (10-minute timeout); on success resume
  the loop, on timeout/failure exit. Everything else logs and continues.
- **`README.md` / `.gitignore`** — document the new flow; git-ignore `token.toml`.

See `CHANGES.md` for the step-by-step checklist.
