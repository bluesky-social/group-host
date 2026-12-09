//! How the host shows itself, as its operator names it (`config::Brand`):
//! its name, logo, pages and backgrounds, for the console to draw
//! (`getBrand`), and its pictures served from here, read as an app's logo
//! is (`apps`), so that a reader's browser asks no other server for them:
//! its logo at `/img/host`, its backgrounds at `/img/background-light`
//! and `/img/background-dark`.

use crate::Host;
use crate::apps::{LOGO_AT_MOST, Logo, kept, served};
use crate::schema::org::atgrp::internal::get_brand::{Backgrounds, Colors, Links, Output};
use crate::time::now_millis;
use atproto::format::Uri;
use atproto::lex;
use atproto_server::Error;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use std::sync::Arc;

/// The most bytes a background may be: a photograph, larger than a logo.
const BACKGROUND_AT_MOST: usize = 2 * 1024 * 1024;

/// `url`, a page the operator set, as its lexicon's format, which it
/// takes: the host's config checks it is http or https.
pub(crate) fn uri(url: &Option<String>) -> Result<Option<Uri>, Error> {
    Ok(url.as_deref().map(lex::kept).transpose()?)
}

/// How the host shows itself: its name and logo, the links to its
/// operator's pages, its backgrounds, its colours and the console's
/// palette it's in, each only when set.
pub async fn get_brand(State(host): State<Arc<Host>>) -> Result<Output, Error> {
    let b = &host.config.brand;
    let mut links = Links::new();
    links.home = uri(&b.home)?;
    links.privacy_policy = uri(&b.privacy_policy)?;
    links.terms_of_service = uri(&b.terms_of_service)?;
    links.support = uri(&b.support)?;
    let mut backgrounds = Backgrounds::new();
    backgrounds.light = uri(&b.background_light)?;
    backgrounds.dark = uri(&b.background_dark)?;
    let mut colors = Colors::new();
    colors.primary = b.primary_color.clone();
    colors.primary_dark = b.primary_color_dark.clone();
    let mut brand = Output::new(links, backgrounds, colors);
    brand.name = b.name.clone();
    brand.logo = uri(&b.logo)?;
    brand.palette = b.palette.clone();
    Ok(brand)
}

impl Host {
    /// The host's own picture `key` names, at `url`, kept or read now:
    /// none when it names none, or when what it names is no image of at
    /// most `at_most` bytes.
    async fn own_image(&self, key: &str, url: Option<&str>, at_most: usize) -> Option<Logo> {
        let url = url?;
        let now = now_millis();
        kept(&self.host_images, key, now, self.read_image(url, at_most)).await
    }
}

/// A picture for a page to draw, or nothing.
fn answer(image: Option<Logo>) -> Response {
    match image {
        Some(image) => served(image),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// The host's logo: nothing when it has none.
pub async fn logo(State(host): State<Arc<Host>>) -> Response {
    let url = host.config.brand.logo.as_deref();
    answer(host.own_image("logo", url, LOGO_AT_MOST).await)
}

/// The host's background in a light colour scheme: nothing when it has none.
pub async fn background_light(State(host): State<Arc<Host>>) -> Response {
    let url = host.config.brand.background_light.as_deref();
    answer(host.own_image("light", url, BACKGROUND_AT_MOST).await)
}

/// The host's background in a dark colour scheme: nothing when it has none.
pub async fn background_dark(State(host): State<Arc<Host>>) -> Response {
    let url = host.config.brand.background_dark.as_deref();
    answer(host.own_image("dark", url, BACKGROUND_AT_MOST).await)
}
