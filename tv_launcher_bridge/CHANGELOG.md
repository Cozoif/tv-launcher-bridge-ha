# Changelog

## 0.4.1

- Fix Jellyfin GET and POST authentication to use the modern `Authorization: MediaBrowser Token="..."` header instead of `X-Emby-Token`, with percent-encoding of the token value.
- Add local HTTP transport regression tests for authentication headers, unauthorized responses, and malformed JSON. No configuration migration is required.
