//! How the host shows itself: its name, logo and pages as its operator
//! names them, for the console (`getBrand`) and as a PDS describes itself
//! (`describeServer`), and its logo served from here (`/img/host`).

mod common;

use axum::Router;
use axum::http::{StatusCode, header};
use axum::routing::get;
use common::{Running, serve, start, start_reachable};
use serde_json::json;
use std::sync::{Arc, Mutex};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

/// What the host serves at `path`: its status and bytes.
async fn picture(h: &Running, path: &str) -> (u16, Vec<u8>) {
    let res = h.http.get(format!("{}{path}", h.url)).send().await;
    let res = res.unwrap();
    (res.status().as_u16(), res.bytes().await.unwrap().to_vec())
}

#[tokio::test]
async fn a_host_named_nothing_shows_the_consoles_own() {
    let h = start(&[], false).await;
    let (status, brand) = h.get("org.atgrp.internal.getBrand", "").await;
    assert_eq!(status, 200, "{brand}");
    assert_eq!(brand, json!({"links": {}, "backgrounds": {}, "colors": {}}));
    let (status, described) = h.get("com.atproto.server.describeServer", "").await;
    assert_eq!(status, 200, "{described}");
    assert_eq!(described["links"], json!({}));
    assert_eq!(described["contact"], json!({}));
    for path in ["/img/host", "/img/background-light", "/img/background-dark"] {
        assert_eq!(picture(&h, path).await.0, 404, "{path}");
    }
}

#[tokio::test]
async fn a_host_serves_its_backgrounds_larger_than_a_logo() {
    // A photograph, past what a logo may be, and one past what any
    // background may be.
    let photo = [PNG, &[0; 300 * 1024]].concat();
    let large = [PNG, &[0; 2 * 1024 * 1024]].concat();
    let (light, dark) = (photo.clone(), large.clone());
    let router = Router::new()
        .route("/light.png", get(move || async move { light }))
        .route("/dark.png", get(move || async move { dark }));
    let site = serve(router).await;
    let (light, dark) = (format!("{site}/light.png"), format!("{site}/dark.png"));
    let h = start_reachable(&[
        ("BACKGROUND_LIGHT_URL", &light),
        ("BACKGROUND_DARK_URL", &dark),
        ("LOGO_URL", &light),
    ])
    .await;
    let (_, brand) = h.get("org.atgrp.internal.getBrand", "").await;
    assert_eq!(brand["backgrounds"], json!({"light": light, "dark": dark}));
    assert_eq!(picture(&h, "/img/background-light").await, (200, photo));
    assert_eq!(picture(&h, "/img/background-dark").await.0, 404);
    // The same picture, as a logo, is too large.
    assert_eq!(picture(&h, "/img/host").await.0, 404);
}

#[tokio::test]
async fn a_host_shows_its_operators_name_logo_and_pages() {
    // The operator's server, whose logo can change under it.
    let logo = Arc::new(Mutex::new(PNG.to_vec()));
    let served = logo.clone();
    let router = Router::new()
        .route(
            "/logo.png",
            get(move || {
                let bytes = served.lock().unwrap().clone();
                async move { bytes }
            }),
        )
        .route(
            "/logo.svg",
            get(|| async { "<svg xmlns='http://www.w3.org/2000/svg'/>" }),
        )
        .route("/gone.png", get(|| async { StatusCode::NOT_FOUND }));
    let site = serve(router).await;
    let logo_url = format!("{site}/logo.png");
    // A host on http, which reads others at any address, as a test's are.
    let h = start_reachable(&[
        ("SERVICE_NAME", "Riverside Groups"),
        ("LOGO_URL", &logo_url),
        ("HOME_URL", "https://riverside.example"),
        ("PRIVACY_POLICY_URL", "https://riverside.example/privacy"),
        ("TERMS_OF_SERVICE_URL", "https://riverside.example/terms"),
        ("SUPPORT_URL", "https://riverside.example/help"),
        ("CONTACT_EMAIL", "hello@riverside.example"),
        ("PRIMARY_COLOR", "#0F766E"),
        ("PALETTE", "slate"),
    ])
    .await;

    let (status, brand) = h.get("org.atgrp.internal.getBrand", "").await;
    assert_eq!(status, 200, "{brand}");
    assert_eq!(
        brand,
        json!({
            "name": "Riverside Groups",
            "logo": logo_url,
            "palette": "slate",
            "links": {
                "home": "https://riverside.example",
                "privacyPolicy": "https://riverside.example/privacy",
                "termsOfService": "https://riverside.example/terms",
                "support": "https://riverside.example/help",
            },
            "backgrounds": {},
            "colors": {"primary": "#0f766e"},
        })
    );

    // As a PDS says it: its policies, and where its operator is written to.
    let (_, described) = h.get("com.atproto.server.describeServer", "").await;
    assert_eq!(
        described["links"],
        json!({
            "privacyPolicy": "https://riverside.example/privacy",
            "termsOfService": "https://riverside.example/terms",
        })
    );
    assert_eq!(
        described["contact"],
        json!({"email": "hello@riverside.example"})
    );

    // Its logo, served from here as an image and nothing more.
    let res = h.http.get(format!("{}/img/host", h.url)).send().await;
    let res = res.unwrap();
    assert_eq!(res.status(), 200);
    for (name, value) in [
        (header::CONTENT_TYPE, "image/png"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; sandbox",
        ),
        (header::CACHE_CONTROL, "private, max-age=600"),
    ] {
        assert_eq!(res.headers()[&name], value, "{name}");
    }
    assert_eq!(res.bytes().await.unwrap(), PNG);

    // Kept as read: a logo changed on its server shows once the kept one
    // is old, not before.
    *logo.lock().unwrap() = b"no image".to_vec();
    assert_eq!(picture(&h, "/img/host").await, (200, PNG.to_vec()));

    // A logo that is no image, or can't be read, is not served.
    for path in ["logo.svg", "gone.png"] {
        let url = format!("{site}/{path}");
        let h = start_reachable(&[("LOGO_URL", &url)]).await;
        assert_eq!(picture(&h, "/img/host").await.0, 404, "{path}");
    }
    // Nor is one at a private address, for a host on https.
    let h = start(&[("LOGO_URL", &logo_url)], false).await;
    assert_eq!(picture(&h, "/img/host").await.0, 404);
}
