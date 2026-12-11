//! Remote machine learning (M12, D-395): the `aether ml` server's routes and the hub's client,
//! failing over along the URL list and giving up (local fallback) when no server answers.

use std::sync::Arc;

use aether_ident::remote_ml::{Health, RemoteMl};
use aether_ml::clap::CLAP_EMBEDDING_DIM;
use aether_ml::onnx::OnnxModel;
use aether_ml::remote::{self, Info, WINDOW_VALUES};
use aether_server::ml_server::{AudioModel, MlServer, router};

/// Answers each window with its first value, repeated.
struct Echo;

impl AudioModel for Echo {
    fn infer_window(&self, window: &[f32]) -> Result<[f32; CLAP_EMBEDDING_DIM], String> {
        Ok([window[0]; CLAP_EMBEDDING_DIM])
    }
}

fn info(sha: String) -> Info {
    Info {
        service: remote::SERVICE.into(),
        protocol: remote::PROTOCOL,
        model_id: "music_audio".into(),
        model_sha256: sha,
        provider: "cuda".into(),
    }
}

fn our_sha() -> String {
    remote::hex(&OnnxModel::ClapAudio.expected_sha256())
}

/// Serves an echo ML server on a free local port; returns its URL.
async fn serve(sha: String) -> String {
    serve_with(sha, None).await
}

async fn serve_with(sha: String, key: Option<&str>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app =
        router(MlServer::new(Arc::new(Echo), info(sha), 2).with_api_key(key.map(str::to_owned)));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

/// A URL nothing listens on.
async fn dead() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    format!("http://{addr}")
}

fn windows(firsts: &[f32]) -> Vec<f32> {
    firsts
        .iter()
        .flat_map(|&v| {
            let mut w = vec![0.0f32; WINDOW_VALUES];
            w[0] = v;
            w
        })
        .collect()
}

#[tokio::test]
async fn the_first_server_that_answers_computes_and_dead_ones_are_marked() {
    let (down, up) = (dead().await, serve(our_sha()).await);
    let ml = RemoteMl::default();
    ml.set_urls(vec![down.clone(), up.clone()]);
    let out = ml.infer(&windows(&[1.5, -2.0, 3.25]), 3).await.unwrap();
    assert_eq!(out.len(), 3);
    assert_eq!((out[0][0], out[1][511], out[2][7]), (1.5, -2.0, 3.25));
    let s = ml.statuses();
    assert_eq!(s[0].health, Health::Error);
    assert_eq!(s[0].error.as_deref(), Some("cannot connect"));
    assert_eq!((s[1].health, s[1].tracks), (Health::Ok, 1));
    // The dead one is skipped now, until a check finds it healthy again.
    ml.infer(&windows(&[0.0]), 1).await.unwrap();
    assert_eq!(ml.statuses()[1].tracks, 2);
    ml.check_all().await;
    let s = ml.statuses();
    assert_eq!((s[0].health, s[1].health), (Health::Error, Health::Ok));
    assert_eq!(s[1].provider.as_deref(), Some("cuda"));
}

#[tokio::test]
async fn no_answer_anywhere_means_local_and_another_model_is_refused() {
    let ml = RemoteMl::default();
    assert!(
        ml.infer(&windows(&[1.0]), 1).await.is_none(),
        "no URL: local"
    );
    let other = serve("00".repeat(32)).await;
    ml.set_urls(vec![dead().await, other]);
    ml.check_all().await;
    let s = ml.statuses();
    assert!(s.iter().all(|s| s.health == Health::Error), "{s:?}");
    assert!(
        s[1].error.as_deref().unwrap().contains("different model"),
        "{s:?}"
    );
    assert!(
        ml.infer(&windows(&[1.0]), 1).await.is_none(),
        "all down: local"
    );
}

#[tokio::test]
async fn the_server_refuses_bodies_that_are_not_whole_windows() {
    let url = serve(our_sha()).await;
    let client = reqwest::Client::new();
    let post = |body: Vec<u8>| client.post(format!("{url}/clap/audio")).body(body).send();
    assert_eq!(post(vec![0; 12]).await.unwrap().status(), 400);
    assert_eq!(post(Vec::new()).await.unwrap().status(), 400);
    let six = remote::encode(&windows(&[0.0; 6]));
    assert_eq!(
        post(six).await.unwrap().status(),
        413,
        "over the body limit"
    );
    let ping: Info = client
        .get(format!("{url}/ping"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ping, info(our_sha()));
}

#[tokio::test]
async fn a_server_with_a_key_serves_only_hubs_sending_it() {
    const KEY: &str = "s3cret-key-0123456789";
    let url = serve_with(our_sha(), Some(KEY)).await;
    let client = reqwest::Client::new();
    let ping = |auth: Option<&str>| {
        let mut r = client.get(format!("{url}/ping"));
        if let Some(a) = auth {
            r = r.header("authorization", a);
        }
        r.send()
    };
    assert_eq!(ping(None).await.unwrap().status(), 401);
    assert_eq!(
        ping(Some("Bearer wrong-key-0123456789"))
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(ping(Some(KEY)).await.unwrap().status(), 401, "Bearer only");
    assert_eq!(
        ping(Some(&format!("Bearer {KEY}"))).await.unwrap().status(),
        200
    );
    let unauthorised = client
        .post(format!("{url}/clap/audio"))
        .body(remote::encode(&windows(&[1.0])))
        .send()
        .await
        .unwrap();
    assert_eq!(unauthorised.status(), 401);

    let ml = RemoteMl::default();
    ml.set_urls(vec![url.clone()]);
    ml.check_all().await;
    assert_eq!(
        ml.statuses()[0].error.as_deref(),
        Some(aether_ident::remote_ml::WRONG_KEY)
    );
    assert!(
        ml.infer(&windows(&[1.0]), 1).await.is_none(),
        "no key: local"
    );
    ml.set_api_key(Some(KEY.into()));
    ml.check_all().await;
    assert_eq!(ml.statuses()[0].health, Health::Ok);
    let out = ml.infer(&windows(&[2.5]), 1).await.unwrap();
    assert_eq!(out[0][0], 2.5);
}

/// Holds each window for a while, so requests pile up.
struct Slow;

impl AudioModel for Slow {
    fn infer_window(&self, window: &[f32]) -> Result<[f32; CLAP_EMBEDDING_DIM], String> {
        std::thread::sleep(std::time::Duration::from_millis(300));
        Ok([window[0]; CLAP_EMBEDDING_DIM])
    }
}

#[tokio::test]
async fn a_flood_is_refused_at_once_past_the_admission_limit() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    // One slot: four requests admitted (one inferring, three waiting), the rest refused.
    let app = router(MlServer::new(Arc::new(Slow), info(our_sha()), 1));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = reqwest::Client::new();
    let body = remote::encode(&windows(&[1.0]));
    let calls = (0..8).map(|_| {
        client
            .post(format!("{url}/{}", remote::CLAP_AUDIO))
            .body(body.clone())
            .send()
    });
    let statuses: Vec<u16> = futures::future::join_all(calls)
        .await
        .into_iter()
        .map(|r| r.unwrap().status().as_u16())
        .collect();
    assert_eq!(
        statuses.iter().filter(|&&s| s == 200).count(),
        4,
        "{statuses:?}"
    );
    assert_eq!(
        statuses.iter().filter(|&&s| s == 503).count(),
        4,
        "{statuses:?}"
    );
}

#[tokio::test]
async fn health_answers_without_the_key() {
    let url = serve_with(our_sha(), Some("s3cret-key-0123456789")).await;
    let res = reqwest::get(format!("{url}/health")).await.unwrap();
    assert_eq!(res.status(), 200);
    assert_eq!(res.text().await.unwrap(), "ok");
}

#[tokio::test]
async fn the_hub_refuses_oversized_answers() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let huge = "x".repeat(1 << 20);
    let app = axum::Router::new().route(
        &format!("/{}", remote::PING),
        axum::routing::get(move || {
            let huge = huge.clone();
            async move { huge }
        }),
    );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let ml = RemoteMl::default();
    ml.set_urls(vec![url]);
    ml.check_all().await;
    let status = &ml.statuses()[0];
    assert_eq!(status.health, Health::Error);
    assert!(
        status.error.as_deref().unwrap().contains("larger than"),
        "{:?}",
        status.error
    );
}

/// A 16-bit mono WAV of `seconds` of a 440 Hz tone at 48 kHz.
fn wav(seconds: u32) -> Vec<u8> {
    let rate = 48_000u32;
    let samples: Vec<i16> = (0..rate * seconds)
        .map(|n| ((n as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 8000.0) as i16)
        .collect();
    let data = (samples.len() * 2) as u32;
    let mut out = Vec::new();
    for part in [
        &b"RIFF"[..],
        &(36 + data).to_le_bytes(),
        b"WAVEfmt ",
        &16u32.to_le_bytes(),
    ] {
        out.extend_from_slice(part);
    }
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn one_upload_gives_clap_and_dsp_and_a_bad_file_leaves_the_server_in_use() {
    let url = serve(our_sha()).await;
    let ml = Arc::new(RemoteMl::default());
    ml.set_urls(vec![url]);
    let (file, hub) = (wav(12), ml.clone());
    let (answer, junk) = tokio::task::spawn_blocking(move || {
        (
            hub.file_blocking(&file, Some("wav")),
            hub.file_blocking(b"not audio at all", Some("flac")),
        )
    })
    .await
    .unwrap();
    // The server prepared the same windows the hub would: one model output each.
    let (local, local_dsp) = remote::decode_file(wav(12).into(), Some("wav")).unwrap();
    let (clap, dsp) = answer.unwrap();
    assert_eq!(clap.len(), local.len());
    assert_eq!(clap[0][0], local[0][0]);
    assert_eq!(dsp, local_dsp);
    assert!(dsp.loudness.is_some());
    assert!(junk.is_none());
    let s = ml.statuses();
    // A file it cannot decode does not mark the server down.
    assert_eq!((s[0].health, s[0].tracks), (Health::Ok, 1));
}

/// Whole files decode beside the model slots: one model slot with four decoders admits eight
/// uploads (two per decoder) and answers each; the rest are refused at once.
#[tokio::test(flavor = "multi_thread")]
async fn decoders_widen_the_file_queue_beyond_the_model_slots() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = router(MlServer::new(Arc::new(Slow), info(our_sha()), 1).with_decoders(4));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = reqwest::Client::new();
    let body = wav(3);
    let calls = (0..12).map(|_| {
        client
            .post(format!("{url}/{}?ext=wav", remote::FILE))
            .body(body.clone())
            .send()
    });
    let statuses: Vec<u16> = futures::future::join_all(calls)
        .await
        .into_iter()
        .map(|r| r.unwrap().status().as_u16())
        .collect();
    assert_eq!(
        statuses.iter().filter(|&&s| s == 200).count(),
        8,
        "{statuses:?}"
    );
    assert_eq!(
        statuses.iter().filter(|&&s| s == 503).count(),
        4,
        "{statuses:?}"
    );
}
