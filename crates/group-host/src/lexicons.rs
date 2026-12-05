//! The lexicons the host answers by, read once: its own methods' and
//! records' (`org.atgrp.*`), and the others' they refer to. Every
//! `org.atgrp.*` method's parameters and JSON input are checked
//! against its lexicon before its handler runs ([`check`]), and a record
//! of one of our own collections an app writes as a group before it is
//! kept ([`check_record`]).

use crate::api::invalid;
use atproto::lexicon::Lexicons;
use atproto_server::Error;
use atproto_server::lexicon::{self, Checker};
use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;
use serde_json::Value;
use std::sync::{Arc, LazyLock};

macro_rules! lexicon {
    ($path:literal) => {
        include_str!(concat!("../../../lexicons/", $path, ".json"))
    };
}

/// Every lexicon under `lexicons/`.
pub const FILES: &[&str] = &[
    lexicon!("org/atgrp/about"),
    lexicon!("org/atgrp/authManageAdmin"),
    lexicon!("org/atgrp/authManageBasic"),
    lexicon!("org/atgrp/authManageMembers"),
    lexicon!("org/atgrp/authModerate"),
    lexicon!("org/atgrp/authParticipate"),
    lexicon!("org/atgrp/cancelJoinRequest"),
    lexicon!("org/atgrp/config"),
    lexicon!("org/atgrp/confirmation"),
    lexicon!("org/atgrp/declaration"),
    lexicon!("org/atgrp/defs"),
    lexicon!("org/atgrp/denyJoinRequest"),
    lexicon!("org/atgrp/inbox"),
    lexicon!("org/atgrp/invite"),
    lexicon!("org/atgrp/labeler"),
    lexicon!("org/atgrp/leaveGroup"),
    lexicon!("org/atgrp/listJoinRequests"),
    lexicon!("org/atgrp/members"),
    lexicon!("org/atgrp/membership"),
    lexicon!("org/atgrp/meta"),
    lexicon!("org/atgrp/mod/defs"),
    lexicon!("org/atgrp/mod/querySelfHistory"),
    lexicon!("org/atgrp/mod/querySubjectHistory"),
    lexicon!("org/atgrp/mod/querySubjects"),
    lexicon!("org/atgrp/mod/submitAppeal"),
    lexicon!("org/atgrp/mod/submitReport"),
    lexicon!("org/atgrp/mod/updateSubject"),
    lexicon!("org/atgrp/policy"),
    lexicon!("org/atgrp/requestJoin"),
    lexicon!("org/atgrp/role"),
    lexicon!("org/atgrp/rule"),
    lexicon!("org/atgrp/space"),
    lexicon!("org/atgrp/internal/activateGroup"),
    lexicon!("org/atgrp/internal/addFounder"),
    lexicon!("org/atgrp/internal/addRecoveryKey"),
    lexicon!("org/atgrp/internal/approveAuthorization"),
    lexicon!("org/atgrp/internal/cancelAccountMove"),
    lexicon!("org/atgrp/internal/checkAddress"),
    lexicon!("org/atgrp/internal/checkGroupHandle"),
    lexicon!("org/atgrp/internal/checkImport"),
    lexicon!("org/atgrp/internal/completeImport"),
    lexicon!("org/atgrp/internal/createAppPassword"),
    lexicon!("org/atgrp/internal/createInviteCode"),
    lexicon!("org/atgrp/internal/createGroup"),
    lexicon!("org/atgrp/internal/deactivateGroup"),
    lexicon!("org/atgrp/internal/declineAuthorization"),
    lexicon!("org/atgrp/internal/declineInvite"),
    lexicon!("org/atgrp/internal/defs"),
    lexicon!("org/atgrp/internal/deleteGroup"),
    lexicon!("org/atgrp/internal/deleteGroupDomain"),
    lexicon!("org/atgrp/internal/disableInviteCode"),
    lexicon!("org/atgrp/internal/deleteLabelDefinition"),
    lexicon!("org/atgrp/internal/finishAccountMove"),
    lexicon!("org/atgrp/internal/getAccountMove"),
    lexicon!("org/atgrp/internal/getActor"),
    lexicon!("org/atgrp/internal/getActorGroups"),
    lexicon!("org/atgrp/internal/getActorInvites"),
    lexicon!("org/atgrp/internal/getAuthorization"),
    lexicon!("org/atgrp/internal/getBrand"),
    lexicon!("org/atgrp/internal/getGroup"),
    lexicon!("org/atgrp/internal/getGroupAuth"),
    lexicon!("org/atgrp/internal/getJoinRequest"),
    lexicon!("org/atgrp/internal/getLogs"),
    lexicon!("org/atgrp/internal/getModSubjectBlob"),
    lexicon!("org/atgrp/internal/getSpaceBlob"),
    lexicon!("org/atgrp/internal/getStats"),
    lexicon!("org/atgrp/internal/getViewer"),
    lexicon!("org/atgrp/internal/importAccount"),
    lexicon!("org/atgrp/internal/importAccountSpace"),
    lexicon!("org/atgrp/internal/listAppPasswords"),
    lexicon!("org/atgrp/internal/listConnectedApps"),
    lexicon!("org/atgrp/internal/listGroupTokens"),
    lexicon!("org/atgrp/internal/listFounders"),
    lexicon!("org/atgrp/internal/listInvites"),
    lexicon!("org/atgrp/internal/listInviteCodes"),
    lexicon!("org/atgrp/internal/listMembers"),
    lexicon!("org/atgrp/internal/listRecoveryKeys"),
    lexicon!("org/atgrp/internal/listSpaceRecords"),
    lexicon!("org/atgrp/internal/migrateActivate"),
    lexicon!("org/atgrp/internal/migrateComplete"),
    lexicon!("org/atgrp/internal/migrateExport"),
    lexicon!("org/atgrp/internal/migratePrepare"),
    lexicon!("org/atgrp/internal/migrateReceive"),
    lexicon!("org/atgrp/internal/provisionGroup"),
    lexicon!("org/atgrp/internal/redeemAdmission"),
    lexicon!("org/atgrp/internal/redeemInviteCode"),
    lexicon!("org/atgrp/internal/removeFounder"),
    lexicon!("org/atgrp/internal/putGroupDomain"),
    lexicon!("org/atgrp/internal/putLabelDefinition"),
    lexicon!("org/atgrp/internal/removeRecoveryKey"),
    lexicon!("org/atgrp/internal/revokeAppPassword"),
    lexicon!("org/atgrp/internal/revokeConnectedApp"),
    lexicon!("org/atgrp/internal/revokeGroupToken"),
    lexicon!("org/atgrp/internal/searchActors"),
    lexicon!("org/atgrp/internal/startAccountMove"),
    lexicon!("org/atgrp/internal/updateGroupHandle"),
    lexicon!("upstream/com/atproto/admin/defs"),
    lexicon!("upstream/com/atproto/identity/resolveHandle"),
    lexicon!("upstream/com/atproto/label/defs"),
    lexicon!("upstream/com/atproto/label/record"),
    lexicon!("upstream/com/atproto/managedspace/policy"),
    lexicon!("upstream/com/atproto/memberspace/defs"),
    lexicon!("upstream/com/atproto/memberspace/listMembers"),
    lexicon!("upstream/com/atproto/memberspace/member"),
    lexicon!("upstream/com/atproto/memberspace/policy"),
    lexicon!("upstream/com/atproto/memberspace/putMembers"),
    lexicon!("upstream/com/atproto/memberspace/removeMembers"),
    lexicon!("upstream/com/atproto/personalspace/policy"),
    lexicon!("upstream/com/atproto/repo/strongRef"),
    lexicon!("upstream/com/atproto/server/defs"),
    lexicon!("upstream/com/atproto/server/describeServer"),
    lexicon!("upstream/com/atproto/space/applyWrites"),
    lexicon!("upstream/com/atproto/space/authorizeSpaceSync"),
    lexicon!("upstream/com/atproto/space/clearRecords"),
    lexicon!("upstream/com/atproto/space/createRecord"),
    lexicon!("upstream/com/atproto/space/createSpace"),
    lexicon!("upstream/com/atproto/space/defs"),
    lexicon!("upstream/com/atproto/space/deleteRecord"),
    lexicon!("upstream/com/atproto/space/deleteSpace"),
    lexicon!("upstream/com/atproto/space/exportSpaceMeta"),
    lexicon!("upstream/com/atproto/space/getBlob"),
    lexicon!("upstream/com/atproto/space/getDelegationToken"),
    lexicon!("upstream/com/atproto/space/getLatestCommit"),
    lexicon!("upstream/com/atproto/space/getRecord"),
    lexicon!("upstream/com/atproto/space/getRepo"),
    lexicon!("upstream/com/atproto/space/getSpace"),
    lexicon!("upstream/com/atproto/space/importRepo"),
    lexicon!("upstream/com/atproto/space/importSpaceMeta"),
    lexicon!("upstream/com/atproto/space/listBlobs"),
    lexicon!("upstream/com/atproto/space/listRecords"),
    lexicon!("upstream/com/atproto/space/listRepoOps"),
    lexicon!("upstream/com/atproto/space/listSpaces"),
    lexicon!("upstream/com/atproto/space/listWriters"),
    lexicon!("upstream/com/atproto/space/notifyCredentialsRevoked"),
    lexicon!("upstream/com/atproto/space/notifyRepoUpdate"),
    lexicon!("upstream/com/atproto/space/policy"),
    lexicon!("upstream/com/atproto/space/putRecord"),
    lexicon!("upstream/com/atproto/space/removeWriter"),
    lexicon!("upstream/com/atproto/space/updateSpace"),
];

/// The lexicons, read once, and the check of calls against them, reading
/// JSON input up to [`INPUT_AT_MOST`].
static CHECKER: LazyLock<Arc<Checker>> = LazyLock::new(|| {
    let docs = FILES.iter().map(|text| {
        let doc: Value = serde_json::from_str(text).expect("a lexicon is JSON");
        doc
    });
    let checker = Checker::new(Lexicons::new(docs)).json_at_most(INPUT_AT_MOST);
    Arc::new(checker)
});

/// The lexicons, read once.
pub fn lexicons() -> &'static Lexicons {
    CHECKER.lexicons()
}

/// The most JSON input a method reads.
pub const INPUT_AT_MOST: usize = 2 * 1024 * 1024;

/// Checks a call to an `org.atgrp.*` method its lexicon describes as
/// atproto-server does: asked with the HTTP method its lexicon's type
/// takes, its parameters, and its input of the encoding it takes, at most
/// [`INPUT_AT_MOST`] and what the lexicon describes. Any other request,
/// one of the others' methods among them, passes as it came.
pub async fn check(request: Request, next: Next) -> Response {
    let method = atproto_server::method(request.uri().path());
    if !method.is_some_and(|n| n.starts_with("org.atgrp.")) {
        return next.run(request).await;
    }
    lexicon::check(State(CHECKER.clone()), request, next).await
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
