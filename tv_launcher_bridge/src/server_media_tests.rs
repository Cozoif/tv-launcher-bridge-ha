//! API-level tests use only ephemeral loopback listeners and synthetic metadata.
use super::*;
use serde_json::{json, Value};

fn request(bridge: Bridge, method: &str, path: &str, authorized: bool) -> (u16, Value) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let url = format!("http://{}{}", server.server_addr(), path);
    let worker = std::thread::spawn(move || handle(&bridge, server.recv().unwrap()));
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let mut response = if method == "GET" {
        let mut r = agent.get(&url);
        if authorized { r = r.header("Authorization", "Bearer fixture-bridge"); }
        r.call().unwrap()
    } else {
        let mut r = agent.post(&url);
        if authorized { r = r.header("Authorization", "Bearer fixture-bridge"); }
        r.send_empty().unwrap()
    };
    let status = response.status().as_u16();
    let body = serde_json::from_str(&response.body_mut().read_to_string().unwrap()).unwrap();
    worker.join().unwrap();
    (status, body)
}

fn bridge_with_metadata(body: Value) -> (Bridge, std::thread::JoinHandle<String>) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}",server.server_addr());
    let worker = std::thread::spawn(move || {
        let req = server.recv_timeout(std::time::Duration::from_secs(2)).unwrap().unwrap();
        let target = format!("{} {}",req.method(),req.url());
        req.respond(tiny_http::Response::from_string(body.to_string())).unwrap();
        target
    });
    let b = Bridge::new(crate::config::Config {
        api_token:"fixture-bridge".into(), jellyfin_api_key:"fixture-jellyfin".into(), jellyfin_url:base,
        companion_url:"http://127.0.0.1:1".into(), ..Default::default()
    });
    (b,worker)
}

#[test]
fn media_api_catalog_is_authenticated_get_only_and_sanitized() {
    let (b,worker) = bridge_with_metadata(json!({"Items":[{
        "Id":"movie","Name":"Avatar","Type":"Movie","ProductionYear":2009,
        "Path":"private-path", "UserData":{"PlaybackPositionTicks":123}, "ProviderIds":{"secret":"x"}
    }]}));
    let (status,body) = request(b,"GET","/jellyfin/catalog?user_id=user%26injected",true);
    assert_eq!(status,200);
    assert_eq!(body["count"],1);
    assert_eq!(body["complete"],true);
    assert_eq!(body["items"][0]["item_id"],"movie");
    assert!(!body.to_string().contains("private-path"));
    assert!(!body.to_string().contains("PlaybackPositionTicks"));
    assert!(!body.to_string().contains("fixture-jellyfin"));
    let target = worker.join().unwrap();
    assert!(target.starts_with("GET /Items?"));
    assert!(target.contains("userId=user%26injected"));
}

#[test]
fn media_api_ambiguity_is_a_successful_clarification_not_playback_error() {
    let (b,worker) = bridge_with_metadata(json!({"Items":[
        {"Id":"m","Name":"Avatar","Type":"Movie"},{"Id":"s","Name":"Avatar","Type":"Series"}
    ]}));
    let (status,body) = request(b,"POST","/watch?show=avatar&user_id=user",true);
    assert_eq!(status,200);
    assert_eq!(body["ok"],true);
    assert_eq!(body["status"],"ambiguous");
    assert_eq!(body["choices"].as_array().unwrap().len(),2);
    assert!(worker.join().unwrap().starts_with("GET /Items?"));
}

#[test]
fn media_api_rejects_unauthenticated_and_wrong_method_without_network() {
    let b = Bridge::new(crate::config::Config {api_token:"fixture-bridge".into(), ..Default::default()});
    for path in ["/jellyfin/catalog?user_id=user","/jellyfin/resolve?show=avatar&user_id=user"] {
        assert_eq!(request(b.clone(),"GET",path,false).0,401);
        assert_eq!(request(b.clone(),"POST",path,true).0,405);
    }
}
