# TV Launcher Bridge

Control a Chromecast with Google TV from Home Assistant over wireless ADB.

1. Install and start the bridge from the Home Assistant app store using this repository. Set an API token and use the app web UI to pair the Chromecast.
2. In HACS, add this repository under Custom repositories as an Integration, then download TV Launcher Bridge and restart Home Assistant.
3. In Settings → Devices & services, add TV Launcher Bridge with host `127.0.0.1`, port `8125`, and the app's API token.

See [bridge setup and pairing](tv_launcher_bridge/DOCS.md).

Prepared voice-media resume-or-start fix: App/add-on **0.5.1** plus Marketplace/HACS
integration **0.4.0**. If integration 0.4.0 is already installed, only the backend
needs this fix; no schema update or HA restart is required solely for 0.5.1.
Older integrations require a separate integration update and Home Assistant restart.
See the [voice-media API and rollout contract](VOICE-MEDIA.md). The 0.5.1 backend
fix is pending review, not deployed.
