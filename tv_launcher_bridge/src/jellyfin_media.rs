//! User-scoped media resolution and safe playback planning for voice commands.
use super::{Bridge, Jellyfin};

#[derive(Default)]
pub struct MediaRequest<'a> {
    pub show: &'a str,
    pub media_type: Option<&'a str>,
    pub item_id: Option<&'a str>,
    pub user_id: Option<&'a str>,
    pub mode: Option<&'a str>,
    pub season: Option<u32>,
    pub episode: Option<u32>,
}

impl Bridge {
    pub fn media_catalog_json(&self, user: &str) -> Result<Value, String> {
        let (jf, _) = self.jellyfin()?;
        let items: Vec<_> = jf.media_catalog(user)?.iter().map(media_summary).collect();
        Ok(json!({"items":items, "count":items.len(), "complete":true}))
    }

    pub fn media_resolve_json(&self, request: &MediaRequest<'_>) -> Result<Value, String> {
        let (jf, _) = self.jellyfin()?;
        jf.resolve_media(request.show, request.user_id.unwrap_or(""), request.media_type, request.item_id)
    }

    pub fn media_command(&self, request: &MediaRequest<'_>, turn_on: bool) -> Result<Value, String> {
        if request.episode.is_some() && request.season.is_none() {
            return Err("specify season and episode for an explicit episode".into());
        }
        if request.mode.is_some_and(|m| !matches!(m, "start" | "resume")) {
            return Err("mode must be start or resume".into());
        }
        let (jf, device) = self.jellyfin()?;
        // Explicit user_id allows a read-only preflight while the TV app is closed.
        // Without it, use only the already signed-in TV session, never another client.
        let user = if let Some(user) = request.user_id {
            user.to_string()
        } else {
            jf.find_tv_session(&device, true)?["UserId"].as_str().unwrap_or("").to_string()
        };
        let catalog = jf.media_catalog(&user)?;
        let mut resolution = jf.resolve_catalog(&catalog, request.show, request.media_type, request.item_id)?;
        if resolution["status"] != "resolved" { return Ok(resolution); }
        let selected = &resolution["item"];
        let id = selected["item_id"].as_str().unwrap();
        let movie = selected["media_type"] == "Movie";
        if movie && (request.season.is_some() || request.episode.is_some()) {
            return Err("season and episode are only valid for a Series".into());
        }
        // A generic series command must never replace a matching active queue.
        if !movie && request.mode != Some("start") && request.episode.is_none() {
            match jf.find_tv_session(&device, true) {
                Ok(session) => {
                    if session["UserId"].as_str() != Some(user.as_str()) {
                        return Err("the TV Jellyfin user changed; refusing playback".into());
                    }
                    let current = &session["NowPlayingItem"];
                    if current["Type"] == "Episode" && current["SeriesId"].as_str() == Some(id)
                        && request.season.is_none_or(|n| current["ParentIndexNumber"].as_u64() == Some(n as u64))
                    {
                        current["Id"].as_str().filter(|id| !id.is_empty())
                            .ok_or("Jellyfin did not identify the current episode; refusing reset")?;
                        let paused = session["PlayState"]["IsPaused"].as_bool()
                            .ok_or("Jellyfin did not return current playback state; refusing reset")?;
                        if paused {
                            let sid = session["Id"].as_str().filter(|s| !s.is_empty())
                                .ok_or("the Jellyfin session has no ID")?;
                            // Unpause preserves the actual position and existing queue.
                            jf.post(&format!("/Sessions/{}/Playing/Unpause", super::url_encode(sid)))?;
                        }
                        resolution["status"] = json!(if paused { "playing" } else { "already_playing" });
                        resolution["episode_id"] = current["Id"].clone();
                        resolution["message"] = json!(if paused { "Am reluat serialul pe TV." } else { "Serialul rulează deja pe TV." });
                        return Ok(resolution);
                    }
                }
                Err(e) if e == "no Jellyfin app is open and signed in on the TV yet" => {}
                Err(e) => return Err(e),
            }
        }
        let resumed = if !movie && request.mode != Some("start") {
            jf.resumable_episode(id, &user, request.season, request.episode)?
        } else { None };
        let (play_id, label, position) = if movie {
            let position = if request.mode != Some("start") {
                let known_position = catalog.iter().find(|i| i["Id"].as_str() == Some(id))
                    .and_then(|i| i["UserData"]["PlaybackPositionTicks"].as_u64());
                jf.movie_position(id, &user, known_position)?
            } else { 0 };
            (id.to_string(), selected["name"].as_str().unwrap().to_string(), position)
        } else if let Some(resumed) = resumed { resumed } else {
            jf.select_episode(id, &user, request.season, request.episode, request.mode == Some("start"))?
        };
        let play = || {
            let session = jf.find_tv_session(&device, true)?;
            if session["UserId"].as_str() != Some(user.as_str()) {
                return Err("the TV Jellyfin user changed; refusing playback".into());
            }
            let message = jf.play_at(&session, &play_id, &label, Some(position))?;
            Ok(message)
        };
        let message = if turn_on { self.with_jellyfin_on_tv(play)? } else { play()? };
        resolution["status"] = json!("playing");
        resolution["message"] = json!(message);
        Ok(resolution)
    }
}
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn regular_episode(item: &Value, series: &str) -> bool {
    item["Type"] == "Episode" && item["SeriesId"].as_str() == Some(series)
        && item["Id"].as_str().is_some_and(|id| !id.is_empty())
        && item["ParentIndexNumber"].as_u64().is_some_and(|n| n > 0)
        && item["IndexNumber"].as_u64().is_some_and(|n| n > 0)
        && item["IsMissing"].as_bool() != Some(true)
        && item["IsVirtualItem"].as_bool() != Some(true)
        && item["LocationType"] != "Virtual"
}

fn ordered_regular(items: Vec<Value>, series: &str) -> Result<Vec<Value>, String> {
    let mut identities = BTreeMap::new();
    let mut coordinates = BTreeMap::new();
    for item in items {
        if item["Type"] != "Episode" || item["SeriesId"].as_str() != Some(series)
            || item["IsMissing"].as_bool() == Some(true)
            || item["IsVirtualItem"].as_bool() == Some(true) || item["LocationType"] == "Virtual"
        { continue; }
        if item["ParentIndexNumber"].as_u64() == Some(0) || item["IndexNumber"].as_u64() == Some(0) { continue; }
        if !regular_episode(&item, series) { return Err("Jellyfin returned incomplete episode metadata; refusing to guess".into()); }
        let id = item["Id"].as_str().unwrap().to_string();
        let coordinate = (item["ParentIndexNumber"].as_u64().unwrap(), item["IndexNumber"].as_u64().unwrap());
        let end = item["IndexNumberEnd"].as_u64().unwrap_or(coordinate.1);
        if end < coordinate.1
            || coordinates.insert(coordinate, id.clone()).is_some_and(|old| old != id)
            || identities.insert(id, item.clone()).is_some_and(|old| old != item)
        { return Err("Jellyfin returned ambiguous episode ordering or history".into()); }
    }
    let episodes: Vec<_> = coordinates.into_values().map(|id| identities.remove(&id).unwrap()).collect();
    for pair in episodes.windows(2) {
        if pair[0]["ParentIndexNumber"] == pair[1]["ParentIndexNumber"]
            && pair[0]["IndexNumberEnd"].as_u64().unwrap_or(pair[0]["IndexNumber"].as_u64().unwrap())
                >= pair[1]["IndexNumber"].as_u64().unwrap()
        { return Err("Jellyfin returned overlapping episode ranges".into()); }
    }
    Ok(episodes)
}

fn normalized(s: &str) -> String {
    s.to_lowercase().split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
}

fn episode_progress(item: &Value) -> Result<(bool, u64), String> {
    let played = item["UserData"]["Played"].as_bool();
    let ticks = item["UserData"]["PlaybackPositionTicks"].as_u64();
    played.zip(ticks).ok_or_else(||
        "Jellyfin episode progress is incomplete or invalid; refusing to guess".into())
}

pub(super) fn media_summary(item: &Value) -> Value {
    json!({"item_id":item["Id"], "name":item["Name"],
        "media_type":item["Type"], "year":item["ProductionYear"]})
}

impl Jellyfin {
    fn movie_position(&self, movie: &str, user: &str, known_position: Option<u64>) -> Result<u64, String> {
        let items = self.episode_pages(&format!(
            "/UserItems/Resume?userId={}&includeItemTypes=Movie&enableUserData=true&enableImages=false",
            super::url_encode(user)))?;
        let candidates: Vec<_> = items.iter().filter(|item| item["Id"].as_str() == Some(movie)).collect();
        if candidates.len() > 1 { return Err("ambiguous Continue Watching movie metadata; refusing playback".into()); }
        if let Some(item) = candidates.first() {
            if item["Type"] != "Movie" || item["IsMissing"].as_bool() == Some(true)
                || item["IsVirtualItem"].as_bool() == Some(true) || item["LocationType"] == "Virtual"
            { return Err("Jellyfin returned invalid Continue Watching movie metadata".into()); }
            return item["UserData"]["PlaybackPositionTicks"].as_u64()
                .ok_or_else(|| "Jellyfin movie progress is incomplete or invalid; refusing to reset".into());
        }
        // No Continue Watching entry: known positive progress resumes; explicit
        // zero starts. Absence of both sources is unknown, never an implicit zero.
        known_position.ok_or_else(|| "Jellyfin movie progress is incomplete or invalid; refusing to reset".into())
    }

    // Read every page before making an ordering decision; never trust server order.
    fn episode_pages(&self, path: &str) -> Result<Vec<Value>, String> {
        let mut items = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        loop {
            let offset = items.len();
            if offset >= 10_000 { return Err("Jellyfin episode pagination exceeded the local safety bound".into()); }
            let response = self.get(&format!("{path}&limit=100&startIndex={offset}"))?;
            let page = response["Items"].as_array().ok_or("Jellyfin did not return episode metadata")?;
            let before = seen.len();
            for item in page { if let Some(id) = item["Id"].as_str() { seen.insert(id.to_string()); } }
            if !page.is_empty() && before == seen.len() { return Err("Jellyfin episode pagination made no progress".into()); }
            items.extend(page.iter().cloned());
            if let Some(total) = response["TotalRecordCount"].as_u64() {
                if items.len() as u64 >= total { break; }
                if page.is_empty() { return Err("Jellyfin episode pagination ended before the reported total".into()); }
            } else if page.len() < 100 { break; }
        }
        Ok(items)
    }

    pub(super) fn next_up_episode(&self, series: &str, user: &str, season: Option<u32>) -> Result<Option<Value>, String> {
        let items = self.episode_pages(&format!(
            "/Shows/NextUp?seriesId={}&userId={}&enableUserData=true&enableImages=false",
            super::url_encode(series), super::url_encode(user)))?;
        if items.iter().any(|e| e["SeriesId"].as_str() != Some(series)) {
            return Err("Jellyfin Next Up returned an episode outside the selected series".into());
        }
        let episodes = ordered_regular(items, series)?;
        for e in episodes.into_iter().filter(|e|
            season.is_none_or(|n| e["ParentIndexNumber"].as_u64() == Some(n as u64)))
        {
            if !episode_progress(&e)?.0 { return Ok(Some(e)); }
        }
        Ok(None)
    }

    fn select_episode(&self, series: &str, user: &str, season: Option<u32>, episode: Option<u32>, start: bool) -> Result<(String, String, u64), String> {
        if !start && episode.is_none() {
            if let Some(e) = self.next_up_episode(series, user, season)? {
                return Ok((e["Id"].as_str().unwrap().to_string(), Self::episode_label(&e),
                    episode_progress(&e)?.1));
            }
        }
        let items = self.episode_pages(&format!(
            "/Shows/{}/Episodes?userId={}&enableUserData=true&isMissing=false&enableImages=false",
            super::url_encode(series), super::url_encode(user)))?;
        if items.iter().any(|e| e["SeriesId"].as_str() != Some(series)) {
            return Err("Jellyfin returned an episode outside the selected series".into());
        }
        let episodes = ordered_regular(items, series)?;
        let candidates: Vec<_> = episodes.iter().filter(|e| {
            season.is_none_or(|n| e["ParentIndexNumber"].as_u64() == Some(n as u64))
                && episode.is_none_or(|n| e["IndexNumber"].as_u64() == Some(n as u64))
        }).collect();
        // Episode numbers repeat across seasons; do not guess an unstated season.
        if episode.is_some() && candidates.len() != 1 { return Err("episode selection is missing or ambiguous; specify season and episode".into()); }
        // Resume and NextUp are authoritative continuation sources. If both are
        // empty, a named title starts at its first regular numeric coordinate,
        // even when watched flags/history contain gaps (not first-unplayed).
        let selected = candidates.first().copied()
            .ok_or("couldn't find an available regular episode")?;
        let position = if start || episode.is_none() { 0 } else { episode_progress(selected)?.1 };
        Ok((selected["Id"].as_str().unwrap().to_string(), Self::episode_label(selected), position))
    }

    fn resumable_episode(&self, series: &str, user: &str, season: Option<u32>, episode: Option<u32>) -> Result<Option<(String, String, u64)>, String> {
        let items = self.episode_pages(&format!(
            "/UserItems/Resume?userId={}&includeItemTypes=Episode&enableUserData=true&enableImages=false",
            super::url_encode(user)))?;
        let episodes = ordered_regular(items, series)?;
        let mut candidates = Vec::new();
        for item in episodes.iter().filter(|item| {
            season.is_none_or(|n| item["ParentIndexNumber"].as_u64() == Some(n as u64))
                && episode.is_none_or(|n| item["IndexNumber"].as_u64() == Some(n as u64))
        }) {
            let (played, _) = episode_progress(item)?;
            if !played { candidates.push(item); }
        }
        if candidates.len() > 1 { return Err("ambiguous Continue Watching episodes; specify season and episode".into()); }
        Ok(candidates.first().map(|item| (item["Id"].as_str().unwrap().to_string(),
            Self::episode_label(item), item["UserData"]["PlaybackPositionTicks"].as_u64().unwrap())))
    }

    pub(super) fn media_catalog(&self, user: &str) -> Result<Vec<Value>, String> {
        if user.trim().is_empty() { return Err("a Jellyfin user_id is required".into()); }
        let mut items = BTreeMap::<String, Value>::new();
        let mut offset = 0;
        loop {
            if offset >= 10_000 { return Err("Jellyfin catalog exceeded the local safety bound".into()); }
            let response = self.get(&format!(
                "/Items?userId={}&includeItemTypes=Movie,Series&recursive=true&enableUserData=true&enableImages=false&sortBy=SortName&sortOrder=Ascending&limit=100&startIndex={offset}",
                super::url_encode(user)))?;
            let page = response["Items"].as_array().ok_or("Jellyfin did not return a media catalog")?;
            let before = items.len();
            for item in page {
                if !matches!(item["Type"].as_str(), Some("Movie" | "Series")) { continue; }
                if item["IsMissing"].as_bool() == Some(true)
                    || item["IsVirtualItem"].as_bool() == Some(true)
                    || item["LocationType"].as_str() == Some("Virtual") { continue; }
                let id = item["Id"].as_str().filter(|v| !v.is_empty()).ok_or("catalog item has no ID")?;
                item["Name"].as_str().filter(|v| !normalized(v).is_empty()).ok_or("catalog item has no title")?;
                if let Some(previous) = items.insert(id.to_string(), item.clone()) {
                    if previous != *item { return Err("Jellyfin returned conflicting catalog IDs".into()); }
                }
            }
            if !page.is_empty() && items.len() == before {
                return Err("Jellyfin catalog pagination made no progress".into());
            }
            let fetched = offset + page.len();
            if let Some(total) = response["TotalRecordCount"].as_u64() {
                if fetched as u64 >= total { break; }
                if page.is_empty() { return Err("Jellyfin catalog ended before the reported total".into()); }
            } else if page.len() < 100 { break; }
            offset = fetched;
        }
        Ok(items.into_values().collect())
    }

    pub(super) fn resolve_media(&self, name: &str, user: &str, kind: Option<&str>, id: Option<&str>) -> Result<Value, String> {
        self.resolve_catalog(&self.media_catalog(user)?, name, kind, id)
    }

    fn resolve_catalog(&self, catalog: &[Value], name: &str, kind: Option<&str>, id: Option<&str>) -> Result<Value, String> {
        if kind.is_some_and(|k| !matches!(k, "Movie" | "Series")) {
            return Err("media_type must be Movie or Series".into());
        }
        let want = normalized(name);
        if id.is_none() && want.is_empty() { return Err("give a title or item_id".into()); }
        if id.is_some_and(|id| id.trim().is_empty()) { return Err("item_id must not be empty".into()); }
        let allowed: Vec<_> = catalog.iter().filter(|i| kind.is_none_or(|k| i["Type"].as_str() == Some(k))).collect();
        let matches: Vec<_> = if let Some(id) = id {
            // An ID never falls back to title matching, nor bypasses the user/type boundary.
            allowed.into_iter().filter(|i| i["Id"].as_str() == Some(id)).collect()
        } else {
            let exact: Vec<_> = allowed.iter().copied().filter(|i| normalized(i["Name"].as_str().unwrap()) == want).collect();
            if !exact.is_empty() { exact } else {
                allowed.into_iter().filter(|i| {
                    let title = normalized(i["Name"].as_str().unwrap());
                    format!(" {title} ").contains(&format!(" {want} "))
                }).collect()
            }
        };
        let choices: Vec<_> = matches.iter().map(|i| media_summary(i)).collect();
        Ok(match choices.len() {
            0 => json!({"status":"not_found", "message":"Nu am găsit titlul în biblioteca Jellyfin.", "choices":[]}),
            1 => json!({"status":"resolved", "message":"Titlu identificat.", "item":choices[0], "choices":[]}),
            _ => json!({"status":"ambiguous", "message":"Am găsit mai multe titluri. Spune filmul sau serialul și titlul complet.", "choices":choices}),
        })
    }
}
