//! Real HTTP transport tests against a loopback fixture, not a live Jellyfin server.
use super::Jellyfin;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::thread;

fn fixture(status: &str, body: &str) -> (Jellyfin, thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let response = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    let worker = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
        let mut reader = BufReader::new(socket.try_clone().unwrap());
        let mut request = String::new();
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" { break; }
            request.push_str(&line);
        }
        socket.write_all(response.as_bytes()).unwrap();
        request
    });
    (Jellyfin { base, key: "dummy key+\"&".into() }, worker)
}

fn assert_auth(request: &str) {
    let lower = request.to_ascii_lowercase();
    assert!(lower.contains("authorization: mediabrowser token=\"dummy%20key%2b%22%26\"\r\n"), "modern encoded auth header missing");
    assert!(!lower.contains("x-emby-token"));
    assert!(!request.lines().next().unwrap().contains("dummy"));
}

#[test]
fn jellyfin_get_info_uses_modern_auth_over_http() {
    let (client, worker) = fixture("200 OK", r#"{"Version":"fixture-only"}"#);
    let result = client.get("/System/Info");
    let request = worker.join().unwrap();
    assert_auth(&request);
    assert!(request.starts_with("GET /System/Info HTTP/1.1\r\n"));
    assert_eq!(result.unwrap()["Version"], "fixture-only");
}

#[test]
fn jellyfin_get_sessions_uses_modern_auth_over_http() {
    let (client, worker) = fixture("200 OK", "[]");
    let result = client.get("/Sessions");
    let request = worker.join().unwrap();
    assert_auth(&request);
    assert!(request.starts_with("GET /Sessions HTTP/1.1\r\n"));
    assert_eq!(result.unwrap(), serde_json::json!([]));
}

#[test]
fn jellyfin_post_uses_modern_auth_only_against_loopback_fixture() {
    let (client, worker) = fixture("204 No Content", "");
    let result = client.post("/auth-test");
    let request = worker.join().unwrap();
    assert_auth(&request);
    assert!(request.starts_with("POST /auth-test HTTP/1.1\r\n"));
    result.unwrap();
}

#[test]
fn jellyfin_unauthorized_is_reported_without_key() {
    let (client, worker) = fixture("401 Unauthorized", "{}");
    let error = client.get("/System/Info").unwrap_err();
    worker.join().unwrap();
    assert!(error.contains("401"));
    assert!(!error.contains(&client.key));
}

#[test]
fn jellyfin_invalid_json_is_reported() {
    let (client, worker) = fixture("200 OK", "not json");
    let error = client.get("/Sessions").unwrap_err();
    worker.join().unwrap();
    assert!(error.contains("Jellyfin server sent something odd"));
}
