# CHANGES — Refresh Token Expiration

Implementation checklist. See `PLAN.md` for rationale.

## 1. `src/oauth.rs` — detect expiration

- [x] Add a `TokenErrorResponse { error: String, error_description: Option<String> }`
      deserialize struct.
- [x] Add a marker error type `RefreshTokenExpired` (unit struct implementing
      `std::error::Error` + `Display`). Keep `get_access_token()` returning
      `anyhow::Result<String>` — no signature churn; callers detect via
      `downcast_ref`.
- [x] In `refresh_token()`, on a non-success response: read the body, try to
      parse it as `TokenErrorResponse`. If `error == "invalid_grant"`, return
      `RefreshTokenExpired` (via `anyhow`); otherwise return the existing generic
      error (transient — retried next poll).
- [x] Change `for_spotify` to take the refresh token as a parameter instead of
      reading `config.refresh_token`.
- [x] On rotation (new `refresh_token` in the response), persist it via the token
      store (`token_store::save`).

## 2. `src/token_store.rs` (new) — `token.toml`

- [x] `load() -> Option<String>`: read `token.toml`, return the refresh token if
      present (return `None` if the file is missing).
- [x] `save(token: &str)`: write `token.toml` as `refresh_token = "..."`.
- [x] `clear()`: delete `token.toml`, ignoring "not found".
- [x] Resolve the path next to the working dir / binary, consistent with how
      `appsettings.toml` is located.
- [x] Register the module in `main.rs` (`mod token_store;`).

## 3. `src/configuration.rs` — drop `refresh_token`

- [x] Remove `refresh_token: Option<String>` from `SpotifyConfig`.

## 4. `src/spotify_setup.rs` — return the token

- [x] Change `run()` to return the refresh token (e.g. `-> anyhow::Result<String>`)
      instead of only printing it.
- [x] Drop the "copy this into appsettings.toml" instructions from the output.

## 5. `src/main.rs` — single mode + auto setup

- [x] Remove `--setup` arg parsing and the `if/else` branch.
- [x] Startup: load config → `token_store::load()` → if `None`, run
      `spotify_setup::run(client_id, client_secret)` and `token_store::save(...)`.
- [x] Pass the refresh token into `playlist_worker::run`.

## 6. `src/playlist_worker.rs` — exit on expiry

- [x] Construct the `Authenticator` with the refresh token passed from `main`.
- [x] Add a shared `exit_if_token_expired(&anyhow::Error)` helper: on a
      `RefreshTokenExpired` error it calls `token_store::clear()`, prints
      "refresh token expired — restart to sign in again", and `std::process::exit(2)`;
      otherwise it returns so the caller handles the error normally.
- [x] In `run()`'s loop, when `poll()` returns `Err(e)`: call the helper, then
      `println!("failed: {e}")` and continue for non-expiry errors.
- [x] Also guard the startup playlist reads (`get_tracks_in_playlist`) with the
      helper, so a token that expired while the program was stopped clears
      `token.toml` and exits cleanly instead of panicking on `.unwrap()`. Other
      startup errors still panic as before.

## 7. Config & docs

- [x] Remove the `refresh_token` line from `appsettings.toml` (commented) and
      `appsettings.local.toml` (live value).
- [x] Add `token.toml` to `.gitignore`.
- [x] `README.md`: remove the `--setup` section; document auto-setup on first
      run + `token.toml`, the 6-month expiry, exit-on-expiry, and the 2026-07-20
      date; drop the "not written back" caveat.

## 8. Verify

- [x] `cargo build` is clean; run `cargo fmt`.

## 9. Re-authorize on expiry instead of exiting (follow-up)

Replaces the "exit on expiry" behavior (§6) with in-process re-authorization,
bounded by a 10-minute timeout.

- [x] `oauth.rs`: add `Authenticator::set_refresh_token(&mut self, String)` —
      swap in a new refresh token and clear the cached access token so the next
      call refreshes.
- [x] `spotify_setup.rs`: wrap the redirect wait (`wait_callback`) in a
      10-minute `tokio::time::timeout` (`AUTH_TIMEOUT_SECS = 10 * 60`); return an
      error if it elapses. Applies to both first-run setup and re-auth.
- [x] `playlist_worker.rs`: replace `exit_if_token_expired` with an async
      `recover_or_continue(&anyhow::Error, &SpotifyConfig, &mut Authenticator) -> bool`.
      On `RefreshTokenExpired`: clear `token.toml`, run the auth flow, and on
      success save + `set_refresh_token` + return `true` (caller resumes); on
      timeout/failure print a message and `exit(2)`. Returns `false` for other
      errors (caller logs and continues).
- [x] `playlist_worker.rs`: poll loop calls the helper; startup playlist reads
      retry after a successful re-auth (small `read_playlist_tracks` helper) and
      still panic on other errors.
- [x] `README.md`: update the expiry note — re-runs authorization (≤10 min) and
      exits only if that times out/fails.
