//! The check of calls against the lexicons the host answers by
//! ([`checker`]), which [`crate::methods`] puts in front of each method it
//! has the lexicon of: its own (`org.atgrp.*`), and the others' it
//! answers or refers to, made into [`crate::schema`] by atproto-lex. And
//! a record of one of our own collections an app writes as a group,
//! checked before it is kept ([`check_record`]).

use crate::api::invalid;
use crate::schema::lexicons;
use atproto_server::Error;
use atproto_server::lexicon::Checker;
use serde_json::Value;

/// The most JSON input a method reads.
pub const INPUT_AT_MOST: usize = 2 * 1024 * 1024;

/// The check of a call against its method's lexicon: asked with the HTTP
/// method its type takes, its parameters, and its input of an encoding
/// it takes, JSON at most [`INPUT_AT_MOST`] and what the lexicon
/// describes.
pub fn checker() -> Checker {
    Checker::from_static(lexicons()).json_at_most(INPUT_AT_MOST)
}

/// What `validationStatus` says of a record of `collection`: `valid` for
/// one of our own collections, or a label, which [`check_record`] checks
/// against its lexicon before it is kept, `unknown` for any other.
pub fn validation(collection: &str) -> &'static str {
    let ours = collection.starts_with("org.atgrp.") || collection == crate::rbac::LABEL;
    match lexicons().def(collection) {
        Some(def) if ours && def["type"] == "record" => "valid",
        _ => "unknown",
    }
}

/// Refuses a record of one of our own collections, or a label, that is
/// not what its lexicon describes; a record of any other collection
/// passes unread.
pub fn check_record(collection: &str, record: &Value) -> Result<(), Error> {
    if validation(collection) == "unknown" {
        return Ok(());
    }
    let checked = lexicons().validate(collection, record);
    checked.map_err(|e| invalid(e.to_string()))
}
