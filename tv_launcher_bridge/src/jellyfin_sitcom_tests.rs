//! Synthetic metadata only; every request is GET to an ephemeral loopback server.
use super::Jellyfin;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::thread;
use std::time::{Duration, Instant};

fn fixture(responses: Vec<(&'static str, Value)>) -> (Jellyfin, thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let worker = thread::spawn(move || {
        let mut paths = Vec::new();
        for (prefix, body) in responses {
            let deadline = Instant::now() + Duration::from_secs(3);
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        if Instant::now() >= deadline { return paths; }
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(e) => panic!("{e}"),
                }
            };
            socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut reader = BufReader::new(socket.try_clone().unwrap());
            let mut first = String::new();
            reader.read_line(&mut first).unwrap();
            assert!(first.starts_with(&format!("GET {prefix}")), "unexpected request: {first}");
            paths.push(first);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" { break; }
            }
            let body = body.to_string();
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
        }
        paths
    });
    (Jellyfin { base, key: "synthetic-only".into() }, worker)
}

fn episode(id: &str, season: u64, number: u64, played: bool) -> Value {
    json!({"Id":id,"SeriesId":"comedy","SeriesName":"Example Comedy","Name":"Example episode",
        "ParentIndexNumber":season,"IndexNumber":number,"UserData":{"Played":played,"PlaybackPositionTicks":0}})
}
fn series() -> Value {
    json!({"Items":[{"Id":"comedy","Name":"Example Comedy","Tags":[" SitCom "],"UserData":{"PlayedPercentage":40.0}}]})
}
fn queues() -> Vec<(&'static str, Value)> {
    vec![("/UserItems/Resume?",json!({"Items":[]})),("/Shows/NextUp?",json!({"Items":[]}))]
}

#[test]
fn fallback_selects_earliest_unplayed_regular_episode_of_started_sitcom() {
    let mut responses = queues();
    responses.push(("/Items?",series()));
    responses.push(("/Shows/comedy/Episodes?",json!({"Items":[
        episode("later",3,1,false),episode("seen",1,1,true),episode("special",0,1,false),episode("next",2,1,false)
    ]})));
    let (client, worker) = fixture(responses);
    let result = client.sitcom_options("test user",1).unwrap();
    assert_eq!(worker.join().unwrap().len(),4);
    assert_eq!(result.len(),1);
    assert_eq!(result[0].episode_id,"next");
    assert_eq!(result[0].position,0);
}

#[test]
fn resume_and_nextup_short_circuit_library_fallback() {
    for resume in [true, false] {
        let mut candidate = episode("priority",1,2,false);
        candidate["UserData"]["PlaybackPositionTicks"] = json!(if resume { 123 } else { 0 });
        let queue = if resume { "/UserItems/Resume?" } else { "/Shows/NextUp?" };
        let mut responses = Vec::new();
        if !resume { responses.push(("/UserItems/Resume?",json!({"Items":[]}))); }
        responses.push((queue,json!({"Items":[candidate]})));
        responses.push(("/Items?",series()));
        let count = responses.len();
        let (client, worker) = fixture(responses);
        let result = client.sitcom_options("test",1).unwrap();
        assert_eq!(worker.join().unwrap().len(),count);
        assert_eq!(result[0].episode_id,"priority");
        assert_eq!(result[0].position,if resume {123} else {0});
    }
}

#[test]
fn unstarted_finished_and_unknown_history_are_not_selected() {
    for episodes in [
        vec![episode("new",1,1,false)],
        vec![episode("done",1,1,true)],
        vec![episode("special",0,1,true),episode("new",1,1,false)],
        vec![episode("seen",1,1,true),json!({"Id":"unknown","ParentIndexNumber":1,"IndexNumber":2})],
    ] {
        let mut responses = queues();
        responses.push(("/Items?",series()));
        responses.push(("/Shows/comedy/Episodes?",json!({"Items":episodes})));
        let (client,worker) = fixture(responses);
        assert!(client.sitcom_options("test",1).unwrap().is_empty());
        assert_eq!(worker.join().unwrap().len(),4);
    }
}

#[test]
fn missing_virtual_invalid_and_in_progress_episodes_are_not_fallback_targets() {
    let mut missing = episode("missing",1,2,false); missing["IsMissing"] = json!(true);
    let mut virtual_item = episode("virtual",1,3,false); virtual_item["LocationType"] = json!("Virtual");
    let mut in_progress = episode("progress",1,4,false); in_progress["UserData"]["PlaybackPositionTicks"] = json!(100);
    let mut invalid = episode("",1,5,false); invalid["IndexNumber"] = Value::Null;
    let mut responses = queues();
    responses.push(("/Items?",series()));
    responses.push(("/Shows/comedy/Episodes?",json!({"Items":[episode("seen",1,1,true),missing,virtual_item,in_progress,invalid,episode("safe",1,6,false)]})));
    let (client,worker) = fixture(responses);
    assert_eq!(client.sitcom_options("test",1).unwrap()[0].episode_id,"safe");
    assert_eq!(worker.join().unwrap().len(),4);
}

#[test]
fn fallback_paginates_series_and_episodes_and_encodes_user() {
    let mut responses = queues();
    responses.push(("/Items?",json!({"Items":vec![json!({"Id":"drama","Name":"Drama","Genres":["Comedy"]});30]})));
    responses.push(("/Items?",series()));
    responses.push(("/Shows/comedy/Episodes?",json!({"Items":(1..=30).map(|n|episode("seen",1,n,true)).collect::<Vec<_>>()})));
    responses.push(("/Shows/comedy/Episodes?",json!({"Items":[episode("next",2,1,false)]})));
    let (client,worker) = fixture(responses);
    assert_eq!(client.sitcom_options("a b&c",1).unwrap()[0].episode_id,"next");
    let paths = worker.join().unwrap();
    assert_eq!(paths.len(),6);
    assert!(paths.iter().all(|p|p.contains("userId=a%20b%26c")));
    assert!(paths[3].contains("startIndex=30"));
    assert!(paths[5].contains("startIndex=30"));
}

#[test]
fn malformed_fallback_metadata_fails_closed() {
    for invalid_episodes in [false,true] {
        let mut responses = queues();
        responses.push(("/Items?",if invalid_episodes { series() } else {json!({})}));
        if invalid_episodes { responses.push(("/Shows/comedy/Episodes?",json!({}))); }
        let count = responses.len();
        let (client,worker) = fixture(responses);
        assert!(client.sitcom_options("test",1).is_err());
        assert_eq!(worker.join().unwrap().len(),count);
    }
}

#[test]
fn fallback_options_respect_limit_and_skip_non_sitcom_nextup() {
    for limit in [1,usize::MAX] {
        let mut responses = vec![
            ("/UserItems/Resume?",json!({"Items":[]})),
            ("/Shows/NextUp?",json!({"Items":[episode("drama",1,2,false)]})),
            ("/Items?",json!({"Items":[{"Id":"comedy","Genres":["Comedy"]}]})),
            ("/Items?",json!({"Items":[
                {"Id":"comedy","Name":"A comedy","Tags":["sitcom"]},
                {"Id":"other","Name":"B comedy","Genres":["Sitcom"]}
            ]})),
            ("/Shows/comedy/Episodes?",json!({"Items":[episode("seen",1,1,true),episode("first",1,2,false)]})),
        ];
        if limit > 1 { responses.push(("/Shows/other/Episodes?",json!({"Items":[episode("seen",1,1,true),episode("second",1,2,false)]}))); }
        let count = responses.len();
        let (client,worker) = fixture(responses);
        let result = client.sitcom_options("test",limit).unwrap();
        assert_eq!(worker.join().unwrap().len(),count);
        assert_eq!(result.len(),if limit == 1 {1} else {2});
        assert_eq!(result[0].episode_id,"first");
    }
}

#[test]
fn no_user_is_rejected_without_http() {
    let client = Jellyfin {base:"http://127.0.0.1:1".into(),key:"synthetic".into()};
    assert!(client.sitcom_options("",1).err().unwrap().contains("no signed-in user"));
}
