# Changelog

## 0.5.0 (prepared; not released)

- Add authenticated GET-only, user-scoped Movie/Series catalog and deterministic exact/whole-word partial title resolution. Ambiguous or missing titles return clarification without launching the TV; stable IDs cannot bypass user or media-type scope.
- Named Series playback defaults to resume: preserve a matching TV queue (Unpause only when paused), otherwise Continue Watching with positive ticks, valid Next Up, then explicit episode history. Only `mode:start` deliberately restarts. Explicit episodes require season. Fail closed on ambiguous or incomplete metadata.
- Preserve the 0.4.3 two-episode queue limitation, movie singleton playback, generic sitcom behavior and launch-app behavior. Without explicit `user_id`, named cold-start now requires an already signed-in TV session; it does not guess a user.
- Prepare matching Marketplace/HACS integration **0.4.0**, adding optional `media_type`, `item_id`, `user_id`, `mode` to `play_show`. Update the App/add-on to **0.5.0** and the integration separately, then restart Home Assistant. App updates alone cannot load the new service schema.
- Add loopback Rust and Python integration-contract tests. Successful command submission is not live playback confirmation; no device installation or playback test is part of this PR. See [voice contract](../VOICE-MEDIA.md).

## 0.4.3

- Mitigate Jellyfin Android TV HTTP 414 failures caused by server-side expansion of a singleton episode command: send the selected episode and its next available regular episode as two distinct IDs. Preserve the selected episode, resume position, selection priority, and existing authentication.
- Build the pair from paginated episode metadata in season/episode order, crossing seasons and skipping specials, missing/virtual entries, duplicates, and the selected episode's multi-episode range. Refuse incomplete or ambiguous metadata without sending a playback command. Non-episode items retain singleton playback after metadata validation.
- Intentional limitation: the explicit episode queue contains only two episodes. If there is no next eligible regular episode (including a final episode or a one-episode series), refuse playback rather than send an auto-expandable singleton. The next episode is chronological, not filtered by watched status. No configuration migration is required.
- Add synthetic loopback HTTP regression tests; no device playback is part of these tests. This is a bridge-side workaround based on the upstream server contract, not an end-to-end verification of every installed server/client version or a fix for Android TV's handling of arbitrary oversized queues. Library changes between metadata lookup and playback can still reduce the pair to one server-resolved ID and re-enable expansion.

## 0.4.2

- Preserve sitcom selection priority: resume an episode first, then Next Up. Only when neither queue contains a sitcom candidate, look for a previously started sitcom in the library.
- Require episode-level watch history; never start an unwatched series. Select the earliest explicitly unplayed regular episode in season/episode order, skipping specials, missing/virtual items, unknown history, and in-progress fallback targets. Never replay a watched episode.
- Paginate library series and episodes, use alphabetical series ordering rather than random selection, and add synthetic loopback HTTP regression tests. Existing authentication is unchanged. No configuration migration is required.

## 0.4.1

- Fix Jellyfin GET and POST authentication to use the modern `Authorization: MediaBrowser Token="..."` header instead of `X-Emby-Token`, with percent-encoding of the token value.
- Add local HTTP transport regression tests for authentication headers, unauthorized responses, and malformed JSON. No configuration migration is required.
