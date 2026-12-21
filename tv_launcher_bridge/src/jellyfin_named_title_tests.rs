// Included in jellyfin_media_tests to share its synthetic loopback fixtures.
#[test]
fn media_movie_default_uses_continuewatching_or_known_progress_else_explicit_zero() {
    for (known, resumed, expected) in [(0, None, 0), (456, None, 456), (0, Some(123), 123), (456, Some(0), 0)] {
        let resume = resumed.map(|ticks| json!({"Id":"movie","Type":"Movie","UserData":{"PlaybackPositionTicks":ticks}}));
        let (jf, worker) = fixture(vec![
            json!({"Items":[{"Id":"movie","Name":"Film","Type":"Movie","UserData":{"PlaybackPositionTicks":known}}]}),
            json!({"Items":resume.into_iter().collect::<Vec<_>>()}), tv(Value::Null,false),
            json!({"Items":[{"Id":"movie","Type":"Movie"}]}),json!({})
        ]);
        assert_eq!(series_bridge(jf).media_command(&super::MediaRequest {
            show:"film",user_id:Some("user"),..Default::default()
        },false).unwrap()["status"],"playing");
        let requests = worker.join().unwrap();
        assert_eq!(requests.len(),5);
        assert!(requests[1].contains("includeItemTypes=Movie"));
        assert!(requests[1].contains("userId=user"));
        assert!(requests.last().unwrap().contains(&format!("itemIds=movie&startPositionTicks={expected}")));
        assert!(!requests.iter().any(|r| r.contains("/Shows/")));
    }
}

#[test]
fn media_movie_incomplete_continuewatching_refuses_before_launch_even_with_known_zero() {
    for data in invalid_progress().into_iter().take(8) {
        let (jf, worker) = fixture(vec![
            json!({"Items":[{"Id":"movie","Name":"Film","Type":"Movie","UserData":{"PlaybackPositionTicks":0}}]}),
            json!({"Items":[{"Id":"movie","Type":"Movie","UserData":data}]}),json!({})
        ]);
        let bridge = super::Bridge::new(crate::config::Config {
            companion_token:"synthetic-companion-token-for-loopback-only".into(),companion_url:jf.base.clone(),
            jellyfin_url:jf.base,jellyfin_api_key:jf.key,..Default::default()
        });
        let result = bridge.media_command(&super::MediaRequest {
            show:"film",user_id:Some("user"),..Default::default()
        },true);
        let requests = worker.join().unwrap();
        assert!(result.unwrap_err().contains("progress"));
        assert_eq!(requests.len(),2,"unexpected traffic: {requests:?}");
        assert!(requests[0].starts_with("GET /Items?"));
        assert!(requests[1].starts_with("GET /UserItems/Resume?"));
        assert!(requests.iter().all(|r| r.starts_with("GET ") && !r.contains(" /status ")));
    }
}
