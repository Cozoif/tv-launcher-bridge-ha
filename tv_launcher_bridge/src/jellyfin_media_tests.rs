//! Local synthetic HTTP fixtures only; no real media server or TV.
include!("jellyfin_named_title_tests.rs");
use super::Jellyfin;
use serde_json::{json, Value};
use std::{io::{BufRead, BufReader, Write}, net::TcpListener, thread, time::{Duration, Instant}};

fn fixture(pages: Vec<Value>) -> (Jellyfin, thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let worker = thread::spawn(move || {
        let mut requests = Vec::new();
        for body in pages {
            let deadline = Instant::now() + Duration::from_secs(2);
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        if Instant::now() > deadline { return requests; }
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(e) => panic!("{e}"),
                }
            };
            socket.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut reader = BufReader::new(socket.try_clone().unwrap());
            let mut request = String::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" { break; }
                request.push_str(&line);
            }
            let body = body.to_string();
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            requests.push(request);
        }
        requests
    });
    (Jellyfin {base, key: "fixture-only".into()}, worker)
}

#[test]
fn media_watch_resolves_ambiguity_before_touching_companion() {
    let (jf, worker) = fixture(vec![
        json!([{"Id":"session","UserId":"user","Client":"Android TV","SupportsRemoteControl":true}]),
        json!({"Items":[{"Id":"m","Name":"Avatar","Type":"Movie"},{"Id":"s","Name":"Avatar","Type":"Series"}]})
    ]);
    let bridge = super::Bridge::new(crate::config::Config {
        jellyfin_url: jf.base.clone(), jellyfin_api_key: jf.key.clone(),
        companion_url: jf.base.clone(), ..Default::default()
    });
    let result = bridge.watch("avatar", None, None);
    assert!(result.unwrap_err().contains("ambiguous"));
    let requests = worker.join().unwrap();
    assert!(requests[0].starts_with("GET /Sessions "));
    assert!(requests.iter().all(|r| r.starts_with("GET ") && !r.contains(" /status ")));
}

#[test]
fn media_typed_exact_partial_and_id_are_deterministic() {
    let page = json!({"Items":[
        {"Id":"m","Name":"Avatar","Type":"Movie"},
        {"Id":"s","Name":"Avatar: The Last Airbender","Type":"Series"},
        {"Id":"m2","Name":"Avatar: The Way of Water","Type":"Movie"},
        {"Id":"e","Name":"Avatar","Type":"Episode"}
    ]});
    for (name, kind, id, status, selected) in [
        (" AVATAR ", None, None, "resolved", "m"),
        ("avatar", Some("Series"), None, "resolved", "s"),
        ("last airbender", None, None, "resolved", "s"),
        ("ava", None, None, "not_found", ""),
        ("nonexistent", None, None, "not_found", ""),
        ("avatar", Some("Series"), Some("m"), "not_found", ""),
        ("ignored", Some("Movie"), Some("m2"), "resolved", "m2"),
        ("ignored", None, Some("e"), "not_found", "")
    ] {
        let (jf, worker) = fixture(vec![page.clone()]);
        let result = jf.resolve_media(name,"user",kind,id).unwrap();
        assert_eq!(result["status"],status);
        if status == "resolved" { assert_eq!(result["item"]["item_id"],selected); }
        assert!(worker.join().unwrap().iter().all(|r| r.starts_with("GET ")));
    }
}

#[test]
fn media_next_up_cannot_escape_selected_series() {
    let (jf, worker) = fixture(vec![json!({"Items":[
        {"Id":"foreign","Type":"Episode","SeriesId":"other","ParentIndexNumber":1,"IndexNumber":1}
    ]})]);
    let result = jf.next_up_episode("series&injected", "user&injected", None);
    assert!(result.is_err(), "foreign Next Up episode must never be selected");
    let requests = worker.join().unwrap();
    assert!(requests[0].contains("seriesId=series%26injected"));
    assert!(requests[0].contains("userId=user%26injected"));
}

#[test]
fn media_catalog_paginates_before_deciding_partial_ambiguity() {
    let (jf, worker) = fixture(vec![
        json!({"Items":[{"Id":"m1","Name":"Avatar One","Type":"Movie"}],"TotalRecordCount":2}),
        json!({"Items":[{"Id":"m2","Name":"Avatar Two","Type":"Movie"}],"TotalRecordCount":2})
    ]);
    let result = jf.resolve_media("avatar","user",Some("Movie"),None).unwrap();
    assert_eq!(result["status"],"ambiguous");
    assert_eq!(result["choices"].as_array().unwrap().len(),2);
    let requests = worker.join().unwrap();
    assert_eq!(requests.len(),2);
    assert!(requests[1].contains("startIndex=1"));
}

#[test]
fn media_no_match_and_wrong_user_never_post_or_launch() {
    for (name, status, changed_user) in [("missing","not_found",false),("avatar","",true)] {
        let mut pages = vec![json!({"Items":[{"Id":"m","Name":"Avatar","Type":"Movie"}]})];
        if changed_user { pages.push(json!({"Items":[]})); pages[0]["Items"][0]["UserData"] = json!({"PlaybackPositionTicks":0}); pages.push(json!([{"Id":"session","UserId":"other","Client":"Android TV","SupportsRemoteControl":true}])); }
        let (jf,worker) = fixture(pages);
        let b = super::Bridge::new(crate::config::Config {jellyfin_url:jf.base, jellyfin_api_key:jf.key,
            companion_url:"http://127.0.0.1:1".into(), ..Default::default()});
        let result = b.media_command(&super::MediaRequest {show:name,user_id:Some("user"),..Default::default()},false);
        if changed_user { assert!(result.unwrap_err().contains("user changed")); }
        else { assert_eq!(result.unwrap()["status"],status); }
        assert!(worker.join().unwrap().iter().all(|r| r.starts_with("GET ")));
    }
}

#[test]
fn media_catalog_refuses_incomplete_or_conflicting_metadata() {
    for pages in [
        vec![json!({"Items":[{"Id":"m","Name":"Avatar","Type":"Movie"}],"TotalRecordCount":2}),json!({"Items":[],"TotalRecordCount":2})],
        vec![json!({"Items":[{"Id":"m","Name":"Avatar","Type":"Movie"}],"TotalRecordCount":2}),json!({"Items":[{"Id":"m","Name":"Other","Type":"Series"}],"TotalRecordCount":2})],
    ] {
        let (jf, worker) = fixture(pages);
        assert!(jf.resolve_media("avatar","user",None,None).is_err());
        assert!(worker.join().unwrap().iter().all(|r| r.starts_with("GET ")));
    }
    let (jf,worker) = fixture(vec![]);
    assert!(jf.resolve_media("avatar","",None,None).is_err());
    assert!(worker.join().unwrap().is_empty());
}

#[test]
fn media_series_resume_preserves_ticks_and_short_queue() {
    for mode in [None, Some("resume")] {
    let episode = json!({"Id":"ep","Name":"Pilot","Type":"Episode","SeriesId":"series","SeriesName":"Show",
        "ParentIndexNumber":1,"IndexNumber":1,"UserData":{"Played":false,"PlaybackPositionTicks":987654}});
    let next = json!({"Id":"next","Type":"Episode","SeriesId":"series","ParentIndexNumber":1,"IndexNumber":2});
    let (jf, worker) = fixture(vec![
        series_catalog(),
        tv(json!({"Id":"foreign","Type":"Episode","SeriesId":"other"}),false),
        json!({"Items":[episode.clone()]}),
        json!([{"Id":"session","UserId":"user","Client":"Android TV","SupportsRemoteControl":true}]),
        json!({"Items":[episode.clone()]}),
        json!({"Items":[next,episode]}),
        json!({})
    ]);
    let bridge = super::Bridge::new(crate::config::Config {
        jellyfin_url:jf.base, jellyfin_api_key:jf.key, ..Default::default()
    });
    let result = bridge.media_command(&super::MediaRequest {
        show:"show", user_id:Some("user"), media_type:Some("Series"), mode, ..Default::default()
    },false).unwrap();
    assert_eq!(result["status"],"playing");
    let requests = worker.join().unwrap();
    let post = requests.last().unwrap().lines().next().unwrap();
    assert!(post.contains("itemIds=ep,next&startPositionTicks=987654"));
    assert!(requests[2].starts_with("GET /UserItems/Resume?"));
    assert!(requests[2].contains("userId=user"));
    assert!(!requests.iter().any(|r| r.contains("/Shows/NextUp")));
    }
}

#[test]
fn media_movie_resume_keeps_position_and_singleton_queue() {
    for (mode, expected) in [(None, true), (Some("resume"), true), (Some("start"), false)] {
        let mut pages = vec![json!({"Items":[{"Id":"movie","Name":"Film","Type":"Movie","UserData":{"PlaybackPositionTicks":123456}}]})];
        if mode != Some("start") { pages.push(json!({"Items":[]})); }
        pages.extend([
            json!([{"Id":"session","UserId":"user","Client":"Android TV","SupportsRemoteControl":true}]),
            json!({"Items":[{"Id":"movie","Type":"Movie"}]}),
            json!({})
        ]);
        let (jf, worker) = fixture(pages);
        let bridge = super::Bridge::new(crate::config::Config {
            jellyfin_url: jf.base, jellyfin_api_key: jf.key, ..Default::default()
        });
        let result = bridge.media_command(&super::MediaRequest {
            show:"film", user_id:Some("user"), media_type:Some("Movie"), mode, ..Default::default()
        },false).unwrap();
        assert_eq!(result["status"],"playing");
        let requests = worker.join().unwrap();
        assert_eq!(requests.len(),if mode == Some("start") { 4 } else { 5 });
        if mode != Some("start") { assert!(requests[1].starts_with("GET /UserItems/Resume?")); }
        let post = requests.last().unwrap().lines().next().unwrap();
        assert!(post.starts_with("POST /Sessions/session/Playing?"));
        assert!(post.contains("itemIds=movie HTTP") || post.contains("itemIds=movie&"));
        assert_eq!(post.contains("startPositionTicks=123456"),expected);
        if mode == Some("start") { assert!(post.contains("startPositionTicks=0"), "explicit start must not silently resume"); }
        assert!(!requests.iter().any(|r| r.contains("/Shows/")));
    }
}

fn series_bridge(jf: Jellyfin) -> super::Bridge {
    super::Bridge::new(crate::config::Config {jellyfin_url:jf.base, jellyfin_api_key:jf.key,
        companion_url:"http://127.0.0.1:1".into(), ..Default::default()})
}
fn series_catalog() -> Value {
    json!({"Items":[{"Id":"series","Name":"Show","Type":"Series"}]})
}
fn regular(id: &str, season: u32, episode: u32, played: bool) -> Value {
    json!({"Id":id,"Type":"Episode","SeriesId":"series","ParentIndexNumber":season,
        "IndexNumber":episode,"UserData":{"Played":played,"PlaybackPositionTicks":0}})
}
fn tv(current: Value, paused: bool) -> Value {
    json!([{"Id":"session","UserId":"user","Client":"Android TV","SupportsRemoteControl":true,
        "NowPlayingItem":current,"PlayState":{"IsPaused":paused,"PositionTicks":7654321}}])
}

#[test]
fn media_currentmatching_is_noop_without_playnow_or_resume_lookup() {
    let (jf, worker) = fixture(vec![series_catalog(),tv(regular("current",2,3,false),false)]);
    let result = series_bridge(jf).media_command(&super::MediaRequest {
        show:"show",user_id:Some("user"),..Default::default()
    },true).unwrap();
    assert_eq!(result["status"],"already_playing");
    assert_eq!(result["episode_id"],"current");
    let requests = worker.join().unwrap();
    assert_eq!(requests.len(),2);
    assert!(requests.iter().all(|r| r.starts_with("GET ")));
}

#[test]
fn media_paused_current_unpauses_without_replacing_queue() {
    let (jf, worker) = fixture(vec![series_catalog(),tv(regular("current",2,3,false),true),json!({})]);
    let result = series_bridge(jf).media_command(&super::MediaRequest {
        show:"show",user_id:Some("user"),..Default::default()
    },false).unwrap();
    assert_eq!(result["status"],"playing");
    let requests = worker.join().unwrap();
    assert_eq!(requests.len(),3);
    assert!(requests[2].starts_with("POST /Sessions/session/Playing/Unpause "));
    assert!(!requests.iter().any(|r| r.contains("playCommand=PlayNow")));
}

#[test]
fn media_empty_resume_nextup_skips_specials_missing_virtual_and_watched() {
    let chosen = regular("chosen",2,4,false);
    let following = regular("following",2,5,false);
    let mut missing = regular("missing",1,1,false); missing["IsMissing"] = json!(true);
    let mut virtual_ep = regular("virtual",1,2,false); virtual_ep["IsVirtualItem"] = json!(true);
    let (jf, worker) = fixture(vec![
        series_catalog(), tv(Value::Null,false), json!({"Items":[]}),
        json!({"Items":[regular("special",0,1,false),missing,virtual_ep,regular("watched",1,3,true),following.clone(),chosen.clone()]}),
        tv(Value::Null,false), json!({"Items":[chosen.clone()]}),
        json!({"Items":[following,chosen]}), json!({})
    ]);
    let result = series_bridge(jf).media_command(&super::MediaRequest {
        show:"show",user_id:Some("user"),..Default::default()
    },false).unwrap();
    assert_eq!(result["status"],"playing");
    let requests = worker.join().unwrap();
    assert!(requests[2].starts_with("GET /UserItems/Resume?"));
    assert!(requests[3].starts_with("GET /Shows/NextUp?"));
    assert!(requests.last().unwrap().contains("itemIds=chosen,following&startPositionTicks=0"));
}

#[test]
fn media_empty_resume_nextup_starts_first_regular_regardless_of_history() {
    for history in ["started", "all_watched", "unknown"] {
        let mut first = regular("first",1,1,true);
        first["UserData"]["PlaybackPositionTicks"] = json!(987654);
        let chosen = regular("chosen",1,2,history == "all_watched");
        let next = regular("next",2,1,history == "all_watched");
        if history == "unknown" { first["UserData"] = Value::Null; }
        let expected = "first,chosen";
        let selected = first.clone();
        let mut missing = regular("missing",1,0,false); missing["IsMissing"] = json!(true);
        let episodes = json!({"Items":[regular("special",0,1,false),next,missing,first,chosen]});
        let (jf, worker) = fixture(vec![
            series_catalog(), tv(Value::Null,false), json!({"Items":[]}),json!({"Items":[]}),
            episodes.clone(),tv(Value::Null,false),json!({"Items":[selected]}),episodes,json!({})
        ]);
        let result = series_bridge(jf).media_command(&super::MediaRequest {
            show:"show",user_id:Some("user"),..Default::default()
        },false).unwrap();
        assert_eq!(result["status"],"playing");
        let requests = worker.join().unwrap();
        assert!(requests.last().unwrap().contains(&format!("itemIds={expected}&startPositionTicks=0")));
        assert!(requests[4].contains("enableUserData=true"));
    }
}

#[test]
fn media_explicit_start_bypasses_resume_and_nextup_and_exact_season_episode_is_authoritative() {
    for (season,episode,expected) in [(None,None,"first"),(Some(2),Some(1),"chosen")] {
        let first = regular("first",1,1,true);
        let chosen = regular("chosen",2,1,true);
        let next = regular("next",2,2,false);
        let selected = if season.is_some() { chosen.clone() } else { first.clone() };
        let episodes = json!({"Items":[next,first,chosen,regular("special",0,1,false)]});
        let (jf, worker) = fixture(vec![
            series_catalog(),episodes.clone(),tv(Value::Null,false),json!({"Items":[selected]}),episodes,json!({})
        ]);
        let result = series_bridge(jf).media_command(&super::MediaRequest {
            show:"show",user_id:Some("user"),mode:Some("start"),season,episode,..Default::default()
        },false).unwrap();
        assert_eq!(result["status"],"playing");
        let requests = worker.join().unwrap();
        assert!(!requests.iter().any(|r| r.contains("/UserItems/Resume") || r.contains("/Shows/NextUp")));
        assert!(requests.last().unwrap().contains(&format!("itemIds={expected},")));
        assert!(requests.last().unwrap().contains("startPositionTicks=0"));
    }
}

#[test]
fn media_ambiguous_resume_fails_closed_before_playback() {
    let mut a = regular("a",1,1,false); a["UserData"]["PlaybackPositionTicks"] = json!(123);
    let mut b = regular("b",2,1,false); b["UserData"]["PlaybackPositionTicks"] = json!(456);
    let (jf, worker) = fixture(vec![series_catalog(),tv(Value::Null,false),json!({"Items":[b,a]})]);
    let result = series_bridge(jf).media_command(&super::MediaRequest {
        show:"show",user_id:Some("user"),..Default::default()
    },false);
    assert!(result.unwrap_err().contains("ambiguous"));
    assert!(worker.join().unwrap().iter().all(|r| r.starts_with("GET ")));
}

#[test]
fn media_legacy_reply_accepts_already_playing_as_success() {
    assert_eq!(super::media_reply(json!({"status":"already_playing","message":"rulează deja"})).unwrap(),"rulează deja");
}

#[test]
fn media_ambiguous_order_and_incomplete_pages_never_post() {
    let cases = vec![
        (vec![json!({"Items":[regular("version_a",1,1,false),regular("version_b",1,1,false)]})], "ambiguous episode"),
        (vec![json!({"Items":[regular("one",1,1,false)],"TotalRecordCount":2}),json!({"Items":[],"TotalRecordCount":2})], "before the reported total"),
    ];
    for (tail, expected) in cases {
        let mut pages = vec![series_catalog(),tv(Value::Null,false),json!({"Items":[]}),json!({"Items":[]})];
        pages.extend(tail);
        let (jf, worker) = fixture(pages);
        let error = series_bridge(jf).media_command(&super::MediaRequest {
            show:"show",user_id:Some("user"),..Default::default()
        },false).unwrap_err();
        assert!(error.contains(expected), "{error}");
        assert!(worker.join().unwrap().iter().all(|r| r.starts_with("GET ")));
    }
}

#[test]
fn media_explicit_episode_resume_ignores_other_series_seasons_specials_and_played() {
    let mut chosen = regular("chosen",2,1,false); chosen["UserData"]["PlaybackPositionTicks"] = json!(13579);
    let mut other = regular("foreign",2,1,false); other["SeriesId"] = json!("other");
    let mut wrong_season = regular("wrong_season",1,1,false); wrong_season["UserData"]["PlaybackPositionTicks"] = json!(8642);
    let mut special = regular("special",0,1,false); special["UserData"]["PlaybackPositionTicks"] = json!(123);
    let mut watched = regular("watched",3,1,true); watched["UserData"]["PlaybackPositionTicks"] = json!(456);
    let next = regular("next",2,2,false);
    let (jf, worker) = fixture(vec![
        series_catalog(), json!({"Items":[other,wrong_season,special,watched,chosen.clone()]}),
        tv(Value::Null,false),json!({"Items":[chosen.clone()]}),json!({"Items":[next,chosen]}),json!({})
    ]);
    let result = series_bridge(jf).media_command(&super::MediaRequest {
        show:"show",user_id:Some("user"),season:Some(2),episode:Some(1),..Default::default()
    },false).unwrap();
    assert_eq!(result["status"],"playing");
    let requests = worker.join().unwrap();
    assert!(requests.last().unwrap().contains("itemIds=chosen,next&startPositionTicks=13579"));
    assert!(!requests.iter().any(|r| r.contains("/Shows/NextUp")));
}

#[test]
fn media_matching_current_from_another_client_or_user_is_not_used() {
    let mut wrong_user = tv(regular("foreign_current",1,1,false),false);
    wrong_user[0]["UserId"] = json!("other");
    let (jf, worker) = fixture(vec![series_catalog(),wrong_user]);
    let result = series_bridge(jf).media_command(&super::MediaRequest {
        show:"show",user_id:Some("user"),..Default::default()
    },false);
    assert!(result.unwrap_err().contains("user changed"));
    assert!(worker.join().unwrap().iter().all(|r| r.starts_with("GET ")));

    let chosen = regular("chosen",2,1,false);
    let next = regular("next",2,2,false);
    let mut phone = tv(regular("foreign_current",1,1,false),false)[0].clone();
    phone["Client"] = json!("phone"); phone["Id"] = json!("phone-session");
    let sessions = json!([phone,tv(Value::Null,false)[0]]);
    let (jf,worker) = fixture(vec![series_catalog(),sessions.clone(),json!({"Items":[]}),
        json!({"Items":[chosen.clone()]}),sessions,json!({"Items":[chosen.clone()]}),
        json!({"Items":[next,chosen]}),json!({})]);
    assert_eq!(series_bridge(jf).media_command(&super::MediaRequest {
        show:"show",user_id:Some("user"),..Default::default()
    },false).unwrap()["status"],"playing");
    let requests = worker.join().unwrap();
    assert!(requests.last().unwrap().starts_with("POST /Sessions/session/Playing?"));
}

#[test]
fn media_season_only_still_prefers_valid_nextup_after_empty_resume() {
    let chosen = regular("chosen",2,4,false);
    let next = regular("next",2,5,false);
    let (jf, worker) = fixture(vec![series_catalog(),tv(Value::Null,false),json!({"Items":[]}),
        json!({"Items":[regular("wrong_season",1,1,false),chosen.clone()]}),
        tv(Value::Null,false),json!({"Items":[chosen.clone()]}),json!({"Items":[next,chosen]}),json!({})]);
    let result = series_bridge(jf).media_command(&super::MediaRequest {
        show:"show",user_id:Some("user"),season:Some(2),..Default::default()
    },false).unwrap();
    assert_eq!(result["status"],"playing");
    let requests = worker.join().unwrap();
    assert!(requests[3].starts_with("GET /Shows/NextUp?"));
    assert!(requests.last().unwrap().contains("itemIds=chosen,next&startPositionTicks=0"));
}

#[test]
fn media_explicit_episode_requires_season_before_any_request() {
    let (jf, worker) = fixture(vec![]);
    let error = series_bridge(jf).media_command(&super::MediaRequest {
        show:"show",user_id:Some("user"),episode:Some(1),..Default::default()
    },false).unwrap_err();
    assert!(error.contains("specify season"),"{error}");
    assert!(worker.join().unwrap().is_empty());
}

#[test]
fn media_currentmatching_special_or_sparse_episode_metadata_never_resets() {
    for current in [regular("special",0,1,false),json!({"Id":"sparse","Type":"Episode","SeriesId":"series"})] {
        let expected = current["Id"].clone();
        let (jf, worker) = fixture(vec![series_catalog(),tv(current,false)]);
        let result = series_bridge(jf).media_command(&super::MediaRequest {
            show:"show",user_id:Some("user"),..Default::default()
        },true).unwrap();
        assert_eq!(result["status"],"already_playing");
        assert_eq!(result["episode_id"],expected);
        assert_eq!(worker.join().unwrap().len(),2);
    }
}

#[test]
fn media_incomplete_regular_metadata_cannot_silently_disappear_from_resume() {
    for field in ["Id","ParentIndexNumber","IndexNumber"] {
        let mut malformed = regular("broken",1,1,false);
        malformed[field] = Value::Null;
        malformed["UserData"]["PlaybackPositionTicks"] = json!(987);
        let (jf, worker) = fixture(vec![series_catalog(),tv(Value::Null,false),
            json!({"Items":[malformed,regular("other",2,2,false)]})]);
        let error = series_bridge(jf).media_command(&super::MediaRequest {
            show:"show",user_id:Some("user"),..Default::default()
        },false).unwrap_err();
        assert!(error.contains("incomplete episode metadata"),"{error}");
        assert!(worker.join().unwrap().iter().all(|r| r.starts_with("GET ")));
    }
}

// Exercise the real command preflight, including turn_on=true. The shared
// loopback server records companion traffic too, so no launch/POST can hide.
#[test]
fn media_movie_resume_rejects_unknown_progress_before_launch() {
    for data in invalid_progress().into_iter().take(8) {
        let movie = json!({"Id":"movie","Name":"Film","Type":"Movie", "UserData":data});
        let (jf, worker) = fixture(vec![json!({"Items":[movie]}), json!({"Items":[]}), json!({})]);
        let bridge = super::Bridge::new(crate::config::Config {
            companion_token:"synthetic-companion-token-for-loopback-only".into(), companion_url:jf.base.clone(), jellyfin_url:jf.base, jellyfin_api_key:jf.key,
            ..Default::default()
        });
        let result = bridge.media_command(&super::MediaRequest {
            show:"film",user_id:Some("user"),mode:Some("resume"),..Default::default()
        },true);
        let requests = worker.join().unwrap();
        assert_eq!(requests.len(),2,"unexpected traffic: {requests:?}");
        assert!(requests[1].starts_with("GET /UserItems/Resume?"));
        assert!(result.unwrap_err().contains("progress"));
        assert!(requests[0].contains("enableUserData=true"));
    }
}

fn invalid_progress() -> Vec<Value> {
    vec![Value::Null, json!({}), json!({"Played":false}),
        json!({"Played":false,"PlaybackPositionTicks":null}),
        json!({"Played":false,"PlaybackPositionTicks":-1}),
        json!({"Played":false,"PlaybackPositionTicks":"0"}),
        json!({"Played":false,"PlaybackPositionTicks":1.5}),
        json!({"Played":false,"PlaybackPositionTicks":true}),
        json!({"PlaybackPositionTicks":123}),
        json!({"Played":null,"PlaybackPositionTicks":123}),
        json!({"Played":"false","PlaybackPositionTicks":123})]
}

#[test]
fn media_resume_episode_rejects_unknown_progress() { reject_episode_progress("Resume"); }
#[test]
fn media_nextup_rejects_unknown_progress() { reject_episode_progress("NextUp"); }
#[test]
fn media_explicit_episode_rejects_unknown_progress() { reject_episode_progress("Explicit"); }

fn reject_episode_progress(source: &str) {
        for data in invalid_progress() {
            let mut broken = regular("broken",1,1,false);
            broken["UserData"] = data.clone();
            let mut pages = vec![series_catalog()];
            if source != "Explicit" { pages.push(tv(Value::Null,false)); }
            if source != "Resume" { pages.push(json!({"Items":[]})); }
            pages.push(json!({"Items":[broken,regular("later",1,2,false)]}));
            let expected = pages.len();
            // Catch a fallback GET, POST or companion request as well as the error.
            pages.push(json!({}));
            let (jf, worker) = fixture(pages);
            let bridge = super::Bridge::new(crate::config::Config {
                companion_token:"synthetic-companion-token-for-loopback-only".into(), companion_url:jf.base.clone(),jellyfin_url:jf.base,jellyfin_api_key:jf.key,
                ..Default::default()
            });
            let result = bridge.media_command(&super::MediaRequest {
                show:"show",user_id:Some("user"),
                season:if source == "Explicit" { Some(1) } else { None },
                episode:if source == "Explicit" { Some(1) } else { None },
                ..Default::default()
            },true);
            let requests = worker.join().unwrap();
            assert_eq!(requests.len(),expected,"{source} {data}: {requests:?}");
            let error = result.unwrap_err();
            assert!(error.contains("progress"),"{source} {data}: {error}");
            assert!(requests.iter().all(|r| r.starts_with("GET ") && !r.contains(" /status ")));
        }
}

#[test]
fn media_explicit_zero_progress_is_valid_and_preserves_resume_identity() {
    for source in ["Movie", "Resume", "NextUp", "Explicit", "Start"] {
        let chosen = regular("chosen",1,1,false);
        let next = regular("next",1,2,false);
        let mut pages = if source == "Movie" {
            vec![json!({"Items":[{"Id":"movie","Name":"Film","Type":"Movie",
                "UserData":{"PlaybackPositionTicks":0}}]})]
        } else { vec![series_catalog()] };
        match source {
            "Resume" => pages.extend([tv(Value::Null,false),json!({"Items":[chosen.clone()]})]),
            "NextUp" => pages.extend([tv(Value::Null,false),json!({"Items":[]}),json!({"Items":[chosen.clone()]})]),
            "Explicit" => pages.extend([json!({"Items":[]}),json!({"Items":[chosen.clone()]})]),
            "Start" => {
                let mut no_history = chosen.clone(); no_history["UserData"] = Value::Null;
                pages.push(json!({"Items":[no_history]}));
            }
            "Movie" => pages.push(json!({"Items":[]})),
            _ => {}
        }
        pages.push(tv(Value::Null,false));
        if source == "Movie" { pages.push(json!({"Items":[{"Id":"movie","Type":"Movie"}]})); }
        else { pages.extend([json!({"Items":[chosen.clone()]}),json!({"Items":[chosen,next]})]); }
        pages.push(json!({}));
        let (jf, worker) = fixture(pages);
        let result = series_bridge(jf).media_command(&super::MediaRequest {
            show:if source == "Movie" { "film" } else { "show" },user_id:Some("user"),
            mode:Some(if source == "Start" { "start" } else { "resume" }),
            season:if source == "Explicit" { Some(1) } else { None },
            episode:if source == "Explicit" { Some(1) } else { None },
            ..Default::default()
        },false);
        let requests = worker.join().unwrap();
        assert_eq!(result.unwrap()["status"],"playing","{source}");
        assert!(requests.last().unwrap().starts_with("POST /Sessions/session/Playing?"));
        assert!(requests.last().unwrap().contains("startPositionTicks=0"),"{source}");
        if source == "Resume" { assert!(!requests.iter().any(|r| r.contains("/Shows/NextUp"))); }
    }
}

#[test]
fn media_legacy_avatar_ambiguity_is_not_first_result() {
    let (jf, worker) = fixture(vec![json!({"Items":[
        {"Id":"movie","Name":"Avatar","Type":"Movie"},
        {"Id":"series","Name":"Avatar","Type":"Series"}
    ]})]);
    let result = jf.find_item("avatar", "user");
    assert!(result.is_err(), "ambiguous movie and series must not silently select one");
    assert!(result.unwrap_err().contains("ambiguous"));
    assert!(worker.join().unwrap().iter().all(|r| r.starts_with("GET ")));
}
