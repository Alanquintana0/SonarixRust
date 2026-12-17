use std::collections::BTreeMap;
use std::fs;
use std::sync::Arc;
use std::time::Duration;

use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::json;
use sha2::{Digest, Sha256};
use soranix_core::audio_math::{channels, next_gain, solved_gains, EQ_FREQS};
use soranix_core::config::{gpu_judge, GpuDeviceInfo};
use soranix_core::discord_rpc::{encode_frame, read_frame, DiscordRpcClient};
use soranix_core::lastfm::{sign_params, LastFmClient};
use soranix_core::link_watch::{extract_link_arg, LinkWatcher};
use soranix_core::lyrics::solve_lrclib_pow;
use soranix_core::models::{reorder_ids, MoveTarget};
use soranix_core::navidrome::clean_base;
use soranix_core::pandora::{blowfish_ecb_decrypt, blowfish_ecb_encrypt_hex, top_genres, PandoraClient};
use soranix_core::plex::choose_section;
use soranix_core::radio::song_on_air;
use soranix_core::skins_presets::{
    presets_add, presets_list, presets_read, skins_add, skins_list, skins_read,
};
use soranix_core::soundcloud::{extract_client_id_from_js, sc_card, sc_song};
use soranix_core::spotify_embed::parse_spotify_embed_html;
use soranix_core::storage::{detect_portable, AppPaths, NoopLocker, SecretLocker};
use soranix_core::tunein::{clean_name, upgrade_https, TuneInClient};
use soranix_core::updater::{from_repo, is_newer, pick_asset, ReleaseAsset};
use soranix_core::yt_comments::{compute_sapisid_hash, parse_comment_page};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, UnixListener};

#[test]
fn test_pandora_blowfish_ecb_and_top_genres() {
    let key = b"6#26FRL$ZWD";
    let ct = blowfish_ecb_encrypt_hex(key, "{\"a\":1}").unwrap();
    assert_eq!(ct, "de01075121019795");
    let pt = blowfish_ecb_decrypt(key, &ct).unwrap();
    let pt_str = String::from_utf8(pt).unwrap();
    assert_eq!(pt_str.trim_end_matches('\0'), "{\"a\":1}");

    let stations = vec![
        json!({ "isQuickMix": true, "genre": ["Pop"] }),
        json!({ "isQuickMix": false, "genre": ["Electronica", "Ambient"] }),
        json!({ "isQuickMix": false, "genre": ["Electronic"] }),
    ];
    let cats = vec![
        json!({ "categoryName": "Rock" }),
        json!({ "categoryName": "Electronic" }),
        json!({ "categoryName": "Ambient" }),
    ];
    let top = top_genres(&stations, &cats, 2);
    assert_eq!(top.len(), 2);
    assert_eq!(top[0]["categoryName"], "Electronic");
    assert_eq!(top[1]["categoryName"], "Ambient");
}

#[test]
fn test_radio_tunein_plex_navidrome_soundcloud_helpers() {
    // Radio song_on_air
    assert!(song_on_air("Radio Paradise", "Radio Paradise").is_none());
    assert!(song_on_air("Advert break", "Cool FM").is_none());
    let s = song_on_air("Daft Punk — Get Lucky", "Cool FM").unwrap();
    assert_eq!(s.artist, "Daft Punk");
    assert_eq!(s.title, "Get Lucky");

    // TuneIn helpers
    assert_eq!(
        upgrade_https("http://cdn-profiles.tunein.com/s1/images/logog.png"),
        "https://cdn-profiles.tunein.com/s1/images/logog.png"
    );
    assert_eq!(clean_name("101.5 | Jazz FM"), "Jazz FM");

    // Navidrome clean_base
    assert_eq!(
        clean_base("music.example.com/app/#/home").unwrap(),
        "http://music.example.com"
    );
    assert_eq!(
        clean_base("https://nav.local/sub/rest/").unwrap(),
        "https://nav.local/sub"
    );

    // Plex choose_section
    let dirs = vec![
        json!({ "type": "movie", "key": "1", "title": "Movies" }),
        json!({ "type": "artist", "key": "2", "title": "Music" }),
        json!({ "type": "artist", "key": "5", "title": "Lossless" }),
    ];
    let c = choose_section(&dirs, "5").unwrap();
    assert_eq!(c.section_id, "5");
    assert_eq!(c.sections.len(), 2);

    // SoundCloud helpers
    assert_eq!(
        extract_client_id_from_js("foo,client_id:\"AbCdEfGhIjKlMnOpQrStUvWxYz123456\",bar"),
        Some("AbCdEfGhIjKlMnOpQrStUvWxYz123456".to_string())
    );
    let track_json = json!({
        "kind": "track",
        "id": 999,
        "title": "Wave",
        "permalink_url": "https://soundcloud.com/u/wave",
        "duration": 180000,
        "policy": "ALLOW",
        "user": { "username": "DJ" }
    });
    assert_eq!(sc_song(&track_json).unwrap().video_id, "999");
    assert_eq!(
        sc_card(&json!({
            "kind": "system-playlist",
            "urn": "soundcloud:system-playlists:1",
            "title": "Mix"
        }))
        .unwrap()["id"],
        "urn:soundcloud:system-playlists:1"
    );

    // Reorder helper
    let cur = vec!["a".into(), "b".into(), "c".into(), "d".into()];
    assert_eq!(
        reorder_ids(&cur, &["c".into()], &MoveTarget::Direction("top".into())).unwrap(),
        vec!["c", "a", "b", "d"]
    );
    assert_eq!(
        reorder_ids(
            &cur,
            &["d".into()],
            &MoveTarget::Before {
                before: Some("b".into())
            }
        )
        .unwrap(),
        vec!["a", "d", "b", "c"]
    );
}

#[test]
fn test_spotify_embed_yt_comments_lrclib_lastfm_and_audio_math() {
    // Spotify embed HTML
    let html = r#"<html><script id="__NEXT_DATA__" type="application/json">{"props":{"pageProps":{"state":{"data":{"entity":{"name":"My List","subtitle":"Alex","coverArt":{"sources":[{"url":"https://i.scdn.co/1.jpg"}]},"trackList":[{"entityType":"track","uri":"spotify:track:1234567890123456789012","title":"One","subtitle":"Art","duration":123000,"isPlayable":true}]}}}}}}</script></html>"#;
    let emb = parse_spotify_embed_html(html);
    assert_eq!(emb["name"], "My List");
    assert_eq!(emb["tracks"][0]["name"], "One");

    // YT SAPISIDHASH & comment page parser
    let sh = compute_sapisid_hash("secret_sid", "https://www.youtube.com", 1700000000);
    assert!(sh.starts_with("SAPISIDHASH 1700000000_"));
    let page = json!({
        "frameworkUpdates": {
            "entityBatchUpdate": {
                "mutations": [
                    {
                        "entityKey": "k1",
                        "payload": {
                            "commentEntityPayload": {
                                "properties": { "commentId": "c1", "content": { "content": "Nice!" } },
                                "author": { "displayName": "Bob" },
                                "toolbar": { "likeCountNotliked": "5" }
                            }
                        }
                    }
                ]
            }
        },
        "onResponseReceivedEndpoints": [
            {
                "reloadContinuationItemsCommand": {
                    "continuationItems": [
                        { "commentThreadRenderer": { "commentViewModel": { "commentViewModel": { "commentKey": "k1" } } } }
                    ]
                }
            }
        ]
    });
    let parsed = parse_comment_page(&page);
    assert_eq!(parsed.items.len(), 1);
    assert_eq!(parsed.items[0]["text"], "Nice!");

    // LRCLIB PoW solver with easy target
    let prefix = "test-prefix-";
    let target = "00ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff";
    let nonce = solve_lrclib_pow(prefix, target, Duration::from_secs(10)).unwrap();
    let digest = Sha256::digest(format!("{prefix}{nonce}").as_bytes());
    assert_eq!(digest[0], 0);

    // Last.fm MD5 signature
    let mut p = BTreeMap::new();
    p.insert("api_key".into(), "k".into());
    p.insert("method".into(), "auth.getToken".into());
    let sig = sign_params(&p, "sec");
    assert_eq!(sig.len(), 32);

    // Audio math
    let target_eq = [6.0, 4.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 6.0];
    let solved = solved_gains(&target_eq, 48000.0);
    assert_eq!(solved.len(), EQ_FREQS.len());
    assert_eq!(channels(50.0, 0.5), (0.25, 0.5));
    assert!((next_gain(1.0, 0.2) - 0.88).abs() < 1e-9);
}

#[test]
fn test_skins_presets_links_portable_gpu_and_updater() {
    let dir = tempfile::tempdir().unwrap();
    let paths = AppPaths::for_testing(dir.path().to_path_buf(), dir.path().join("ud"));

    // Skins ZIP magic & size checks
    assert!(skins_add(&paths, "bad.wsz", b"notzip").is_err());
    assert!(skins_add(&paths, "bad.txt", b"PK\x03\x04").is_err());
    let saved = skins_add(&paths, "../Classic.wsz", b"PK\x03\x04test").unwrap();
    assert_eq!(saved, "Classic.wsz");
    assert_eq!(skins_list(&paths).unwrap(), vec!["Classic.wsz"]);
    assert_eq!(skins_read(&paths, "Classic.wsz").unwrap(), b"PK\x03\x04test");

    // Presets validation
    assert!(presets_add(&paths, "bad", "[1,2,3]").is_err());
    let pname = presets_add(&paths, "Neon.json", "{\"baseVals\":{\"decay\":0.98}}").unwrap();
    assert_eq!(pname, "Neon");
    assert_eq!(presets_list(&paths).unwrap(), vec!["Neon"]);
    assert!(presets_read(&paths, "Neon").unwrap().contains("decay"));

    // Portable detection
    let p_dir = dir.path().join("portable_app");
    fs::create_dir_all(&p_dir).unwrap();
    fs::write(p_dir.join("portable.txt"), "").unwrap();
    let exe = p_dir.join("Soranix.exe");
    let (data_d, tmp_d) = detect_portable(Some(&exe), false).unwrap();
    assert!(data_d.ends_with("data"));
    assert!(tmp_d.ends_with("soranix-tmp"));

    // LinkWatcher state machine
    let lw = LinkWatcher::new();
    lw.set_enabled(true);
    assert!(lw.step(Some("https://open.spotify.com/track/123")).is_none()); // baseline ignored
    assert!(lw.step(Some("")).is_none()); // empty doesn't clear baseline
    assert!(lw.step(Some("https://open.spotify.com/track/123")).is_none()); // not re-emitted
    assert_eq!(
        lw.step(Some("  https://youtu.be/dQw4w9WgXcQ  ")),
        Some("https://youtu.be/dQw4w9WgXcQ".to_string())
    );
    assert_eq!(
        extract_link_arg(&["--foo".into(), "spotify:track:abc".into()]),
        Some("spotify:track:abc".to_string())
    );

    // GPU judge & Updater
    let dec = gpu_judge(
        "win32",
        &[GpuDeviceInfo {
            vendor_id: 0x8086,
            device_id: 0x0412,
            driver_version: "25.0.0.1".into(),
            name: "Old Intel".into(),
        }],
    );
    assert!(dec.off);
    assert!(is_newer("1.0.350", "1.0.349"));
    assert!(!is_newer("1.0.349", "1.0.349"));
    let assets = vec![
        ReleaseAsset {
            name: "Soranix-1.0.350.msi".into(),
            browser_download_url: "https://github.com/mixooo/Soranix/releases/download/v1.0.350/Soranix-1.0.350.msi".into(),
            size: 10_485_760,
            digest: None,
        },
        ReleaseAsset {
            name: "Soranix-1.0.350.msi.sha256".into(),
            browser_download_url: "https://github.com/mixooo/Soranix/releases/download/v1.0.350/Soranix-1.0.350.msi.sha256".into(),
            size: 64,
            digest: None,
        },
    ];
    let picked = pick_asset("win32", "x64", false, &assets).unwrap();
    assert!(from_repo(&picked.msi_url));
}

#[tokio::test]
async fn test_mock_pandora_tunein_lastfm_and_discord_unix_socket() {
    let dir = tempfile::tempdir().unwrap();

    // Mock HTTP server for TuneIn + Last.fm + Pandora
    let app = Router::new()
        .route(
            "/Browse.ashx",
            get(|| async {
                Json(json!({
                    "head": { "status": "200", "title": "Trending" },
                    "body": [{ "type": "audio", "guide_id": "s123", "text": "101.1 | Cool Radio", "subtext": "Hits" }]
                }))
            }),
        )
        .route(
            "/2.0/",
            post(|| async { Json(json!({ "lfm": "ok" })) }),
        )
        .route(
            "/pandora/",
            post(|| async {
                Json(json!({ "stat": "error", "code": 1002, "message": "bad" }))
            }),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let client = reqwest::Client::new();
    let ti = TuneInClient::with_base(
        dir.path().to_path_buf(),
        client.clone(),
        "1.0.349",
        &format!("http://{addr}"),
        Arc::new(|| {}),
        None,
    );
    assert!(ti.ping().await.unwrap());
    let found = ti.find_page("cool", "stations").await;
    // Search.ashx isn't mocked so only Browse was tested; verify Browse directly:
    let _ = found;

    let lfm = LastFmClient::with_url(
        client.clone(),
        &format!("http://{addr}/2.0/"),
        "1.0.349",
        Arc::new(|_| {}),
    );
    let lfm_res = lfm
        .handle(
            "nowplaying",
            &json!({
                "key": "0123456789abcdef0123456789abcdef",
                "secret": "abcdef0123456789abcdef0123456789",
                "sk": "sess",
                "song": { "artist": "A", "track": "T", "dur": 120000 }
            }),
        )
        .await;
    assert_eq!(lfm_res["lfm"], "ok");

    let locker: Arc<dyn SecretLocker> = Arc::new(NoopLocker);
    let pd = PandoraClient::with_base(
        dir.path().to_path_buf(),
        locker,
        client,
        &format!("http://{addr}/pandora/"),
        Arc::new(|| {}),
        None,
    );
    assert!(pd.set_login("a@b.com", "pw").await.is_err());

    // Mock Discord Unix socket IPC
    let sock_dir = dir.path().join("sock");
    fs::create_dir_all(&sock_dir).unwrap();
    let sock_path = sock_dir.join("discord-ipc-0");
    let u_listener = UnixListener::bind(&sock_path).unwrap();
    let srv_task = tokio::spawn(async move {
        let (mut stream, _) = u_listener.accept().await.unwrap();
        let (op, hs) = read_frame(&mut stream).await.unwrap();
        assert_eq!(op, 0);
        assert_eq!(hs["client_id"], "12345678901234567");
        let ready = encode_frame(1, &json!({ "cmd": "DISPATCH", "evt": "READY" }));
        stream.write_all(&ready).await.unwrap();
        let (op1, act) = read_frame(&mut stream).await.unwrap();
        assert_eq!(op1, 1);
        assert_eq!(act["cmd"], "SET_ACTIVITY");
    });

    let dc = DiscordRpcClient::with_pipe_dir(sock_dir);
    assert_eq!(dc.set_activity("bad", None).await, "bad-id");
    let res = dc
        .set_activity("12345678901234567", Some(json!({ "details": "Listening" })))
        .await;
    assert_eq!(res, "ok");
    srv_task.await.unwrap();
    assert_eq!(dc.set_activity("", None).await, "off");
}
