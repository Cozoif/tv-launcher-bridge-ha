//! Synthetic HTTP-only fixtures: never starts the bridge or contacts a device.
use super::Jellyfin;
use serde_json::{Value, json};
use std::{io::{BufRead, BufReader, Write}, net::TcpListener, thread, time::{Duration, Instant}};

fn episode(id: &str, season: u64, number: u64) -> Value {
    json!({"Id":id,"Type":"Episode","SeriesId":"series","ParentIndexNumber":season,"IndexNumber":number})
}
fn fixture(responses: Vec<(&'static str, Value)>) -> (Jellyfin, thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let worker = thread::spawn(move || {
        let mut requests = Vec::new();
        for (prefix, body) in responses {
            let deadline = Instant::now() + Duration::from_secs(5);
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
            socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut request = String::new();
            let mut reader = BufReader::new(socket.try_clone().unwrap());
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" { break; }
                request.push_str(&line);
            }
            // Return data even for an unexpected method, so the baseline fails on the queue assertion.
            let matches = request.starts_with(prefix);
            let body = body.to_string();
            let response = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            socket.write_all(response.as_bytes()).unwrap();
            requests.push(request);
            if !matches { return requests; }
        }
        requests
    });
    (Jellyfin { base, key: "fixture-only".into() }, worker)
}
fn session() -> Value { json!({"Id":"session","UserId":"user"}) }

#[test]
fn short_queue_incomplete_total_is_refused_without_post() {
    let (client, worker) = fixture(vec![
        ("GET /Items?",json!({"Items":[episode("selected",1,1)]})),
        ("GET /Shows/series/Episodes?",json!({"Items":[episode("selected",1,1),episode("next",1,2)],"TotalRecordCount":3})),
        ("GET /Shows/series/Episodes?",json!({"Items":[],"TotalRecordCount":3})),
        ("POST ",json!({})),
    ]);
    assert!(client.play(&session(), "selected", "Example", 0).unwrap_err().contains("before the reported total"));
    assert_eq!(worker.join().unwrap().len(), 3);
}

#[test]
fn short_queue_invalid_session_or_empty_id_never_posts() {
    for (session, id) in [(json!({}), "selected"),(session(), "")] {
        let (client, worker) = fixture(vec![("POST ",json!({}))]);
        assert!(client.play(&session, id, "Example", 0).is_err());
        assert!(worker.join().unwrap().is_empty());
    }
}

#[test]
fn short_queue_anonymous_episode_is_refused() {
    let (client, worker) = fixture(vec![
        ("GET /Items?",json!({"Items":[episode("selected",1,1)]})),
        ("POST ",json!({})),
    ]);
    assert!(client.play(&json!({"Id":"session"}), "selected", "Example", 0).unwrap_err().contains("no signed-in user"));
    assert_eq!(worker.join().unwrap().len(), 1);
}

#[test]
fn short_queue_honors_total_count_when_server_returns_smaller_pages() {
    let (client, worker) = fixture(vec![
        ("GET /Items?",json!({"Items":[episode("selected",1,1)]})),
        ("GET /Shows/series/Episodes?",json!({"Items":[episode("selected",1,1),episode("later",1,3)],"TotalRecordCount":3})),
        ("GET /Shows/series/Episodes?",json!({"Items":[episode("next",1,2)],"TotalRecordCount":3})),
        ("POST ",json!({})),
    ]);
    client.play(&session(), "selected", "Example", 0).unwrap();
    let requests = worker.join().unwrap();
    assert!(requests.last().unwrap().lines().next().unwrap().contains("itemIds=selected,next HTTP"));
    assert_eq!(requests.len(), 4);
    assert!(requests[2].contains("startIndex=2"));
}

#[test]
fn short_queue_paginates_before_ordering_and_does_not_skip_played_next() {
    let mut next = episode("next",2,1); next["UserData"] = json!({"Played":true});
    let mut first: Vec<Value> = (1..=99).map(|n| episode(&format!("earlier{n}"),1,n)).collect();
    first.push(episode("selected",1,100));
    let (client, worker) = fixture(vec![
        ("GET /Items?",json!({"Items":[episode("selected",1,100)]})),
        ("GET /Shows/series/Episodes?",json!({"Items":first})),
        ("GET /Shows/series/Episodes?",json!({"Items":[episode("later",2,2),next]})),
        ("POST ",json!({})),
    ]);
    client.play(&session(), "selected", "Example", 0).unwrap();
    let requests = worker.join().unwrap();
    assert!(requests[1].contains("startIndex=0"));
    assert!(requests[2].contains("startIndex=100"));
    let post = requests[3].lines().next().unwrap();
    assert!(post.contains("itemIds=selected,next HTTP"));
    assert!(!post.contains("startPositionTicks"));
}

#[test]
fn short_queue_movie_remains_single_and_encodes_identifiers() {
    let (client, worker) = fixture(vec![
        ("GET /Items?",json!({"Items":[{"Id":"movie&x","Type":"Movie"}]})),
        ("POST ",json!({})),
    ]);
    client.play(&json!({"Id":"session/x","UserId":"user&x"}), "movie&x", "Example", 0).unwrap();
    let requests = worker.join().unwrap();
    assert!(requests[0].contains("ids=movie%26x&userId=user%26x"));
    assert!(requests[1].starts_with("POST /Sessions/session%2Fx/Playing?playCommand=PlayNow&itemIds=movie%26x HTTP"));
}

#[test]
fn short_queue_bad_metadata_never_falls_back_to_singleton() {
    for metadata in [json!({}), json!({"Items":[]}), json!({"Items":[{"Id":"selected"}]}), json!({"Items":[{"Id":"selected","Type":"Episode"}]})] {
        let (client, worker) = fixture(vec![("GET /Items?",metadata),("POST ",json!({}))]);
        assert!(client.play(&session(), "selected", "Example", 0).is_err());
        let requests = worker.join().unwrap();
        assert_eq!(requests.len(), 1);
    }
}

#[test]
fn short_queue_missing_selected_or_unplayable_selection_is_refused() {
    for field in ["IsMissing", "IsVirtualItem", "LocationType", "ParentIndexNumber", "IndexNumber", "Id", "SeriesId", "Type"] {
        let mut selected = episode("selected",1,1);
        selected[field] = match field {
            "IsMissing" | "IsVirtualItem" => json!(true),
            "LocationType" => json!("Virtual"),
            "ParentIndexNumber" | "IndexNumber" => json!(0),
            _ => json!("other"),
        };
        let (client, worker) = fixture(vec![
            ("GET /Items?",json!({"Items":[episode("selected",1,1)]})),
            ("GET /Shows/series/Episodes?",json!({"Items":[selected,episode("next",1,2)]})),
            ("POST ",json!({})),
        ]);
        assert!(client.play(&session(), "selected", "Example", 0).is_err(), "field {field}");
        assert_eq!(worker.join().unwrap().len(), 2);
    }
}

#[test]
fn short_queue_conflicting_duplicate_id_is_refused() {
    let (client, worker) = fixture(vec![
        ("GET /Items?",json!({"Items":[episode("selected",1,1)]})),
        ("GET /Shows/series/Episodes?",json!({"Items":[episode("selected",1,1),episode("selected",1,2),episode("next",1,3)]})),
        ("POST ",json!({})),
    ]);
    assert!(client.play(&session(), "selected", "Example", 0).unwrap_err().contains("ambiguous"));
    assert_eq!(worker.join().unwrap().len(), 2);
}

#[test]
fn short_queue_repeated_full_page_fails_closed() {
    let page = json!({"Items":(1..=100).map(|n| episode(&format!("e{n}"),1,n)).collect::<Vec<_>>()});
    let (client, worker) = fixture(vec![
        ("GET /Items?",json!({"Items":[episode("e1",1,1)]})),
        ("GET /Shows/series/Episodes?",page.clone()),
        ("GET /Shows/series/Episodes?",page),
        ("POST ",json!({})),
    ]);
    let result = client.play(&session(), "e1", "Example", 0);
    let requests = worker.join().unwrap();
    assert!(result.unwrap_err().contains("pagination made no progress"));
    assert_eq!(requests.len(), 3);
}

#[test]
fn short_queue_rejects_ambiguous_order_without_post() {
    let (client, worker) = fixture(vec![
        ("GET /Items?",json!({"Items":[episode("selected",1,1)]})),
        ("GET /Shows/series/Episodes?",json!({"Items":[episode("selected",1,1),episode("a",1,2),episode("b",1,2)]})),
        ("POST ",json!({})),
    ]);
    let result = client.play(&session(), "selected", "Example", 0);
    let requests = worker.join().unwrap();
    assert!(result.is_err(), "ambiguous episode order must not silently pick an ID");
    assert!(requests.iter().all(|request| request.starts_with("GET ")));
}

#[test]
fn short_queue_skips_episodes_inside_selected_multi_episode_range() {
    let mut selected = episode("selected",1,1);
    selected["IndexNumberEnd"] = json!(2);
    let (client, worker) = fixture(vec![
        ("GET /Items?",json!({"Items":[selected.clone()]})),
        ("GET /Shows/series/Episodes?",json!({"Items":[selected,episode("overlap",1,2),episode("next",1,3)]})),
        ("POST ",json!({})),
    ]);
    client.play(&session(), "selected", "Example", 0).unwrap();
    let requests = worker.join().unwrap();
    assert!(requests.last().unwrap().lines().next().unwrap().contains("itemIds=selected,next HTTP"));
}

#[test]
fn short_queue_final_episode_refuses_singleton_without_post() {
    let selected = episode("last", 8, 24);
    let (client, worker) = fixture(vec![
        ("GET /Items?",json!({"Items":[selected.clone()]})),
        ("GET /Shows/series/Episodes?",json!({"Items":[episode("previous",8,23),selected]})),
        // Catch an unsafe POST. A refused queue just drops this pending listener after five seconds.
        ("POST ",json!({})),
    ]);
    let result = client.play(&session(), "last", "Example", 42);
    let requests = worker.join().unwrap();
    assert!(result.is_err(), "singleton episode must not be sent: {result:?}");
    assert!(result.unwrap_err().contains("no next regular episode"));
    assert!(requests.iter().all(|request| request.starts_with("GET ")));
}

#[test]
fn short_queue_preserves_resume_and_crosses_season_without_specials_or_duplicates() {
    let selected = episode("selected", 1, 24);
    let mut missing = episode("missing", 2, 1); missing["IsMissing"] = json!(true);
    let mut virtual_item = episode("virtual", 2, 2); virtual_item["IsVirtualItem"] = json!(true);
    let (client, worker) = fixture(vec![
        ("GET /Items?",json!({"Items":[selected.clone()]})),
        ("GET /Shows/series/Episodes?",json!({"Items":[episode("later",2,4),episode("special",0,1),selected.clone(),missing,virtual_item,episode("next",2,3),selected]})),
        ("POST /Sessions/session/Playing?",json!({})),
    ]);
    let result = client.play(&session(), "selected", "Example", 123456789);
    let requests = worker.join().unwrap();
    result.unwrap();
    let post = requests.iter().find(|r| r.starts_with("POST ")).unwrap();
    assert!(post.starts_with("POST /Sessions/session/Playing?playCommand=PlayNow&itemIds=selected,next&startPositionTicks=123456789 HTTP/1.1"), "wrong bounded queue: {post}");
    assert_eq!(requests.len(), 3);
    for request in requests {
        assert!(request.to_ascii_lowercase().contains("authorization: mediabrowser"));
        assert!(!request.contains("x-emby-token"));
        assert!(!request.lines().next().unwrap().contains("fixture-only"));
    }
}
