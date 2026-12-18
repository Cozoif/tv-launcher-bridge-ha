# Changelog

## 0.4.2

- Preserve sitcom selection priority: resume an episode first, then Next Up. Only when neither queue contains a sitcom candidate, look for a previously started sitcom in the library.
- Require episode-level watch history; never start an unwatched series. Select the earliest explicitly unplayed regular episode in season/episode order, skipping specials, missing/virtual items, unknown history, and in-progress fallback targets. Never replay a watched episode.
- Paginate library series and episodes, use alphabetical series ordering rather than random selection, and add synthetic loopback HTTP regression tests. Existing authentication is unchanged. No configuration migration is required.

## 0.4.1

- Fix Jellyfin GET and POST authentication to use the modern `Authorization: MediaBrowser Token="..."` header instead of `X-Emby-Token`, with percent-encoding of the token value.
- Add local HTTP transport regression tests for authentication headers, unauthorized responses, and malformed JSON. No configuration migration is required.
