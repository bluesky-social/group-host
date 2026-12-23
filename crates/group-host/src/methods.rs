//! Every XRPC method the host answers, routed by atproto-server's
//! [`Methods`], each by the module its lexicon makes ([`crate::schema`])
//! and behind that lexicon's check ([`crate::lexicons::checker`]), as the
//! reference PDS has it: asked with the HTTP method its type takes, its
//! parameters, and its input of an encoding it takes and what the lexicon
//! describes, else refused before its handler runs. Ours are
//! `org.atgrp.*`; the others' lexicons are under `lexicons/upstream`, as
//! the reference PDS holds them. Any other method is proxied where
//! `atproto-proxy` says.

use crate::admin::Operator;
use crate::app_passwords::Refreshing;
use crate::group_api::{Caller, Doer, Member};
use crate::oauth_resource::Acting;
use crate::preferences::Preferring;
use crate::schema::app::bsky::actor;
use crate::schema::com::atproto::{identity, memberspace, repo, server, space, sync};
use crate::schema::org::atgrp::{self, internal, mod_};
use crate::space_api::{Reader, ServiceCaller, SpaceCredential};
use crate::token_writes::{NAMES_AT_MOST, RECORDS_AT_MOST};
use crate::{
    Host, account_move, actor_search, actors, admin, api, app_passwords, authority_api,
    authorization, brand, firehose, founders, group_api, group_domain, group_handle, group_invites,
    group_join, group_lifecycle, group_members, group_spaces, group_tokens, import, import_space,
    index_api, lexicons, mcp, memberspace as members, migration, moderation, preferences,
    provision, proxy, recovery, space_api, space_archive, token_writes,
};
use atproto_server::methods::Methods;
use axum::Router;
use axum::extract::{Request, State};
use axum::handler::Handler;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{MethodRouter, get};
use std::sync::Arc;

/// The host's methods, as routes.
pub(crate) fn router() -> Router<Arc<Host>> {
    Router::from(methods())
}

/// The host's methods.
fn methods() -> Methods<Arc<Host>> {
    let methods = Methods::new(lexicons::checker());
    theirs(ours(methods))
        // Uploads, and a repo's or a space's archive, are limited by their
        // handlers once they know who sends them, as the reference's are.
        .input_unlimited(repo::upload_blob::Main)
        .input_unlimited(space::import_repo::Main)
        .input_unlimited(space::import_space_meta::Main)
        // A space write's JSON, as atproto's PDS limits it: more for one
        // that carries records than for one that only names them.
        .input_at_most(space::create_record::Main, RECORDS_AT_MOST)
        .input_at_most(space::put_record::Main, RECORDS_AT_MOST)
        .input_at_most(space::apply_writes::Main, RECORDS_AT_MOST)
        .input_at_most(space::delete_record::Main, NAMES_AT_MOST)
        .input_at_most(space::clear_records::Main, NAMES_AT_MOST)
        // Preferences, as the reference PDS reads any JSON body.
        .input_at_most(actor::put_preferences::Main, preferences::BODY_AT_MOST)
        .otherwise(proxied())
        .invalid_path(unnamed)
}

/// The `org.atgrp.*` methods. Who calls, where a method needs to know, is
/// found before the check reads what they sent, as the reference checks
/// its caller first (`auth_first_for`, beside each method): a member, by
/// their service auth or the console's cookie (`Member`, or `Caller` if
/// they need not say); either that or an app signed in as the group
/// (`Doer`); or one of the host's operators (`Operator`).
fn ours(methods: Methods<Arc<Host>>) -> Methods<Arc<Host>> {
    methods
        .procedure(
            atgrp::cancel_join_request::Main,
            group_join::cancel_join_request,
        )
        .auth_first_for::<Member, _>(atgrp::cancel_join_request::Main)
        .procedure(
            atgrp::deny_join_request::Main,
            group_join::deny_join_request,
        )
        .auth_first_for::<Doer, _>(atgrp::deny_join_request::Main)
        .procedure(atgrp::leave_group::Main, group_members::leave_group)
        .auth_first_for::<Member, _>(atgrp::leave_group::Main)
        .query(
            atgrp::list_join_requests::Main,
            group_join::list_join_requests,
        )
        .auth_first_for::<Doer, _>(atgrp::list_join_requests::Main)
        .procedure(atgrp::request_join::Main, group_join::request_join)
        .auth_first_for::<Member, _>(atgrp::request_join::Main)
        .procedure(
            internal::activate_group::Main,
            group_lifecycle::activate_group,
        )
        .auth_first_for::<Member, _>(internal::activate_group::Main)
        .procedure(internal::add_founder::Main, founders::add_founder)
        .auth_first_for::<Operator, _>(internal::add_founder::Main)
        .procedure(internal::add_recovery_key::Main, recovery::add_recovery_key)
        .auth_first_for::<Member, _>(internal::add_recovery_key::Main)
        .procedure(
            internal::approve_authorization::Main,
            authorization::approve_authorization,
        )
        .auth_first_for::<Member, _>(internal::approve_authorization::Main)
        .procedure(
            internal::cancel_account_move::Main,
            account_move::cancel_account_move,
        )
        .auth_first_for::<Member, _>(internal::cancel_account_move::Main)
        .query(internal::check_address::Main, api::check_address)
        .query(
            internal::check_group_handle::Main,
            group_handle::check_group_handle,
        )
        .auth_first_for::<Member, _>(internal::check_group_handle::Main)
        .query(internal::check_import::Main, import::check_import)
        .auth_first_for::<Member, _>(internal::check_import::Main)
        .procedure(internal::complete_import::Main, import::complete_import)
        .auth_first_for::<Member, _>(internal::complete_import::Main)
        .procedure(
            internal::create_app_password::Main,
            app_passwords::create_app_password,
        )
        .auth_first_for::<Member, _>(internal::create_app_password::Main)
        .procedure(internal::create_group::Main, group_api::create_group)
        .auth_first_for::<Member, _>(internal::create_group::Main)
        .procedure(
            internal::create_invite_code::Main,
            founders::create_invite_code,
        )
        .auth_first_for::<Operator, _>(internal::create_invite_code::Main)
        .procedure(
            internal::deactivate_group::Main,
            group_lifecycle::deactivate_group,
        )
        .auth_first_for::<Member, _>(internal::deactivate_group::Main)
        .procedure(
            internal::decline_authorization::Main,
            authorization::decline_authorization,
        )
        .auth_first_for::<Member, _>(internal::decline_authorization::Main)
        .procedure(
            internal::decline_invite::Main,
            group_invites::decline_invite,
        )
        .auth_first_for::<Member, _>(internal::decline_invite::Main)
        .procedure(internal::delete_group::Main, group_lifecycle::delete_group)
        .auth_first_for::<Member, _>(internal::delete_group::Main)
        .procedure(
            internal::delete_group_domain::Main,
            group_domain::delete_group_domain,
        )
        .auth_first_for::<Member, _>(internal::delete_group_domain::Main)
        .procedure(
            internal::delete_label_definition::Main,
            moderation::delete_label_definition,
        )
        .auth_first_for::<Member, _>(internal::delete_label_definition::Main)
        .procedure(
            internal::disable_invite_code::Main,
            founders::disable_invite_code,
        )
        .auth_first_for::<Operator, _>(internal::disable_invite_code::Main)
        .procedure(
            internal::finish_account_move::Main,
            account_move::finish_account_move,
        )
        .auth_first_for::<Member, _>(internal::finish_account_move::Main)
        .query(
            internal::get_account_move::Main,
            account_move::get_account_move,
        )
        .auth_first_for::<Member, _>(internal::get_account_move::Main)
        .query(internal::get_actor::Main, actors::get_actor)
        .auth_first_for::<Member, _>(internal::get_actor::Main)
        .query(internal::get_actor_groups::Main, actors::get_actor_groups)
        .auth_first_for::<Member, _>(internal::get_actor_groups::Main)
        .query(
            internal::get_actor_invites::Main,
            group_invites::get_actor_invites,
        )
        .auth_first_for::<Member, _>(internal::get_actor_invites::Main)
        .query(
            internal::get_authorization::Main,
            authorization::get_authorization,
        )
        .auth_first_for::<Member, _>(internal::get_authorization::Main)
        .query(internal::get_brand::Main, brand::get_brand)
        .query(internal::get_group::Main, group_api::get_group)
        .auth_first_for::<Caller, _>(internal::get_group::Main)
        .procedure(internal::get_group_auth::Main, group_tokens::get_group_auth)
        .auth_first_for::<Member, _>(internal::get_group_auth::Main)
        .query(
            internal::get_join_request::Main,
            group_join::get_join_request,
        )
        .auth_first_for::<Member, _>(internal::get_join_request::Main)
        .query(internal::get_logs::Main, admin::get_logs)
        .auth_first_for::<Operator, _>(internal::get_logs::Main)
        .query(
            internal::get_mod_subject_blob::Main,
            moderation::get_mod_subject_blob,
        )
        .auth_first_for::<Member, _>(internal::get_mod_subject_blob::Main)
        .query(internal::get_space_blob::Main, index_api::get_space_blob)
        .auth_first_for::<Member, _>(internal::get_space_blob::Main)
        .query(internal::get_stats::Main, admin::get_stats)
        .auth_first_for::<Operator, _>(internal::get_stats::Main)
        .query(internal::get_viewer::Main, actors::get_viewer)
        .auth_first_for::<Caller, _>(internal::get_viewer::Main)
        .procedure(internal::import_account::Main, import::import_account)
        .auth_first_for::<Member, _>(internal::import_account::Main)
        .procedure(
            internal::import_account_space::Main,
            import_space::import_account_space,
        )
        .auth_first_for::<Member, _>(internal::import_account_space::Main)
        .query(
            internal::list_app_passwords::Main,
            app_passwords::list_app_passwords,
        )
        .auth_first_for::<Member, _>(internal::list_app_passwords::Main)
        .query(
            internal::list_connected_apps::Main,
            mcp::list_connected_apps,
        )
        .auth_first_for::<Member, _>(internal::list_connected_apps::Main)
        .query(internal::list_founders::Main, founders::list_founders)
        .auth_first_for::<Operator, _>(internal::list_founders::Main)
        .query(
            internal::list_group_tokens::Main,
            group_tokens::list_group_tokens,
        )
        .auth_first_for::<Member, _>(internal::list_group_tokens::Main)
        .query(
            internal::list_invite_codes::Main,
            founders::list_invite_codes,
        )
        .auth_first_for::<Operator, _>(internal::list_invite_codes::Main)
        .query(internal::list_invites::Main, group_invites::list_invites)
        .auth_first_for::<Member, _>(internal::list_invites::Main)
        .query(internal::list_members::Main, group_api::list_members)
        .auth_first_for::<Member, _>(internal::list_members::Main)
        .query(
            internal::list_recovery_keys::Main,
            recovery::list_recovery_keys,
        )
        .auth_first_for::<Member, _>(internal::list_recovery_keys::Main)
        .query(
            internal::list_space_records::Main,
            index_api::list_space_records,
        )
        .auth_first_for::<Member, _>(internal::list_space_records::Main)
        .procedure(
            internal::migrate_activate::Main,
            migration::migrate_activate,
        )
        .auth_first_for::<Member, _>(internal::migrate_activate::Main)
        .procedure(
            internal::migrate_complete::Main,
            migration::migrate_complete,
        )
        .auth_first_for::<Member, _>(internal::migrate_complete::Main)
        .query(internal::migrate_export::Main, migration::migrate_export)
        .procedure(internal::migrate_prepare::Main, migration::migrate_prepare)
        .auth_first_for::<Member, _>(internal::migrate_prepare::Main)
        .procedure(internal::migrate_receive::Main, migration::migrate_receive)
        .auth_first_for::<Member, _>(internal::migrate_receive::Main)
        .procedure(internal::provision_group::Main, provision::provision_group)
        .auth_first_for::<Member, _>(internal::provision_group::Main)
        .procedure(
            internal::put_group_domain::Main,
            group_domain::put_group_domain,
        )
        .auth_first_for::<Member, _>(internal::put_group_domain::Main)
        .procedure(
            internal::put_label_definition::Main,
            moderation::put_label_definition,
        )
        .auth_first_for::<Member, _>(internal::put_label_definition::Main)
        .procedure(internal::redeem_admission::Main, founders::redeem_admission)
        .auth_first_for::<Member, _>(internal::redeem_admission::Main)
        .procedure(
            internal::redeem_invite_code::Main,
            founders::redeem_invite_code,
        )
        .auth_first_for::<Member, _>(internal::redeem_invite_code::Main)
        .procedure(internal::remove_founder::Main, founders::remove_founder)
        .auth_first_for::<Operator, _>(internal::remove_founder::Main)
        .procedure(
            internal::remove_recovery_key::Main,
            recovery::remove_recovery_key,
        )
        .auth_first_for::<Member, _>(internal::remove_recovery_key::Main)
        .procedure(
            internal::restore_group::Main,
            group_lifecycle::restore_group,
        )
        .auth_first_for::<Operator, _>(internal::restore_group::Main)
        .procedure(
            internal::revoke_app_password::Main,
            app_passwords::revoke_app_password,
        )
        .auth_first_for::<Member, _>(internal::revoke_app_password::Main)
        .procedure(
            internal::revoke_connected_app::Main,
            mcp::revoke_connected_app,
        )
        .auth_first_for::<Member, _>(internal::revoke_connected_app::Main)
        .procedure(
            internal::revoke_group_token::Main,
            group_tokens::revoke_group_token,
        )
        .auth_first_for::<Member, _>(internal::revoke_group_token::Main)
        .query(internal::search_actors::Main, actor_search::search_actors)
        .procedure(
            internal::start_account_move::Main,
            account_move::start_account_move,
        )
        .auth_first_for::<Member, _>(internal::start_account_move::Main)
        .procedure(
            internal::take_down_group::Main,
            group_lifecycle::take_down_group,
        )
        .auth_first_for::<Operator, _>(internal::take_down_group::Main)
        .procedure(
            internal::update_group_handle::Main,
            group_handle::update_group_handle,
        )
        .auth_first_for::<Member, _>(internal::update_group_handle::Main)
        .query(
            mod_::query_self_history::Main,
            moderation::query_self_history,
        )
        .auth_first_for::<Member, _>(mod_::query_self_history::Main)
        .query(
            mod_::query_subject_history::Main,
            moderation::query_subject_history,
        )
        .auth_first_for::<Doer, _>(mod_::query_subject_history::Main)
        .query(mod_::query_subjects::Main, moderation::query_subjects)
        .auth_first_for::<Doer, _>(mod_::query_subjects::Main)
        .procedure(mod_::submit_appeal::Main, moderation::submit_appeal)
        .auth_first_for::<Member, _>(mod_::submit_appeal::Main)
        .procedure(mod_::submit_report::Main, moderation::submit_report)
        .auth_first_for::<Member, _>(mod_::submit_report::Main)
        .procedure(mod_::update_subject::Main, moderation::update_subject)
        .auth_first_for::<Doer, _>(mod_::update_subject::Main)
}

/// The others' methods the host answers, by their lexicons as the
/// reference PDS holds them: a repo's, its sync, the sessions, a space's
/// and its members', the server's and identity's few, and Bluesky's
/// preferences, which a group keeps. Who calls, where a method needs to
/// know, is found first, as the reference checks its caller first: a
/// group session's (`Acting`); for preferences, unless they are another
/// AppView's, sent on (`Preferring`); a session's refresh token
/// (`Refreshing`); a notification's service auth, before its input
/// (`ServiceCaller`); a space's reader, that session reading its own repo
/// there or a space credential's holder (`Reader`); or the space's
/// authority's syncer, by its credential alone (`SpaceCredential`).
///
/// The methods that read their own bodies (`uploadBlob`, `importRepo`,
/// `importSpaceMeta`) take the body as it streams in, once they know who
/// sends it and how much they may. The firehose's frames are its own
/// events, encoded as they were kept, and go unchecked.
fn theirs(methods: Methods<Arc<Host>>) -> Methods<Arc<Host>> {
    methods
        .query(actor::get_preferences::Main, preferences::get_preferences)
        .auth_first_for::<Preferring, _>(actor::get_preferences::Main)
        .procedure(actor::put_preferences::Main, preferences::put_preferences)
        .auth_first_for::<Preferring, _>(actor::put_preferences::Main)
        .query(identity::resolve_handle::Main, api::resolve_handle)
        .query(memberspace::list_members::Main, members::list_members)
        .auth_first_for::<Acting, _>(memberspace::list_members::Main)
        .procedure(memberspace::put_members::Main, members::put_members)
        .auth_first_for::<Acting, _>(memberspace::put_members::Main)
        .procedure(memberspace::remove_members::Main, members::remove_members)
        .auth_first_for::<Acting, _>(memberspace::remove_members::Main)
        .procedure(repo::apply_writes::Main, token_writes::apply_writes)
        .auth_first_for::<Acting, _>(repo::apply_writes::Main)
        .procedure(repo::create_record::Main, token_writes::create_record)
        .auth_first_for::<Acting, _>(repo::create_record::Main)
        .procedure(repo::delete_record::Main, token_writes::delete_record)
        .auth_first_for::<Acting, _>(repo::delete_record::Main)
        .query(repo::describe_repo::Main, api::describe_repo)
        .query(repo::get_record::Main, api::get_record)
        .query(repo::list_records::Main, api::list_records)
        .procedure(repo::put_record::Main, token_writes::put_record)
        .auth_first_for::<Acting, _>(repo::put_record::Main)
        .procedure(repo::upload_blob::Main, token_writes::upload_blob)
        .auth_first_for::<Acting, _>(repo::upload_blob::Main)
        .procedure(server::create_session::Main, app_passwords::create_session)
        .procedure(server::delete_session::Main, app_passwords::delete_session)
        .auth_first_for::<Refreshing, _>(server::delete_session::Main)
        .query(server::describe_server::Main, api::describe_server)
        .query(server::get_service_auth::Main, proxy::get_service_auth)
        .auth_first_for::<Acting, _>(server::get_service_auth::Main)
        .query(server::get_session::Main, token_writes::get_session)
        .auth_first_for::<Acting, _>(server::get_session::Main)
        .procedure(
            server::refresh_session::Main,
            app_passwords::refresh_session,
        )
        .auth_first_for::<Refreshing, _>(server::refresh_session::Main)
        .procedure(space::apply_writes::Main, token_writes::space_apply_writes)
        .auth_first_for::<Acting, _>(space::apply_writes::Main)
        .procedure(
            space::authorize_space_sync::Main,
            authority_api::authorize_space_sync,
        )
        .procedure(
            space::clear_records::Main,
            token_writes::space_clear_records,
        )
        .auth_first_for::<Acting, _>(space::clear_records::Main)
        .procedure(
            space::create_record::Main,
            token_writes::space_create_record,
        )
        .auth_first_for::<Acting, _>(space::create_record::Main)
        .procedure(space::create_space::Main, group_spaces::create_space)
        .auth_first_for::<Acting, _>(space::create_space::Main)
        .procedure(
            space::delete_record::Main,
            token_writes::space_delete_record,
        )
        .auth_first_for::<Acting, _>(space::delete_record::Main)
        .procedure(space::delete_space::Main, group_spaces::delete_space)
        .auth_first_for::<Acting, _>(space::delete_space::Main)
        .query(
            space::export_space_meta::Main,
            space_archive::export_space_meta,
        )
        .auth_first_for::<Acting, _>(space::export_space_meta::Main)
        .query(space::get_blob::Main, space_api::get_blob)
        .auth_first_for::<Reader, _>(space::get_blob::Main)
        .query(
            space::get_delegation_token::Main,
            group_spaces::get_delegation_token,
        )
        .auth_first_for::<Acting, _>(space::get_delegation_token::Main)
        .query(space::get_latest_commit::Main, space_api::get_latest_commit)
        .auth_first_for::<Reader, _>(space::get_latest_commit::Main)
        .query(space::get_record::Main, space_api::get_record)
        .auth_first_for::<Reader, _>(space::get_record::Main)
        .query(space::get_repo::Main, space_api::get_repo)
        .auth_first_for::<Reader, _>(space::get_repo::Main)
        .query(space::get_space::Main, group_spaces::get_space)
        .auth_first_for::<Acting, _>(space::get_space::Main)
        .procedure(space::import_repo::Main, space_archive::import_repo)
        .auth_first_for::<Acting, _>(space::import_repo::Main)
        .procedure(
            space::import_space_meta::Main,
            space_archive::import_space_meta,
        )
        .auth_first_for::<Acting, _>(space::import_space_meta::Main)
        .query(space::list_blobs::Main, space_api::list_blobs)
        .auth_first_for::<Reader, _>(space::list_blobs::Main)
        .query(space::list_records::Main, space_api::list_records)
        .auth_first_for::<Reader, _>(space::list_records::Main)
        .query(space::list_repo_ops::Main, space_api::list_repo_ops)
        .auth_first_for::<Reader, _>(space::list_repo_ops::Main)
        .query(space::list_spaces::Main, group_spaces::list_spaces)
        .auth_first_for::<Acting, _>(space::list_spaces::Main)
        .query(space::list_writers::Main, authority_api::list_writers)
        .auth_first_for::<SpaceCredential, _>(space::list_writers::Main)
        .procedure(
            space::notify_credentials_revoked::Main,
            space_api::notify_credentials_revoked,
        )
        .auth_first_for::<ServiceCaller, _>(space::notify_credentials_revoked::Main)
        .procedure(
            space::notify_repo_update::Main,
            authority_api::notify_repo_update,
        )
        .auth_first_for::<ServiceCaller, _>(space::notify_repo_update::Main)
        .procedure(space::put_record::Main, token_writes::space_put_record)
        .auth_first_for::<Acting, _>(space::put_record::Main)
        .procedure(space::remove_writer::Main, group_spaces::remove_writer)
        .auth_first_for::<Acting, _>(space::remove_writer::Main)
        .procedure(space::update_space::Main, group_spaces::update_space)
        .auth_first_for::<Acting, _>(space::update_space::Main)
        .query(sync::get_blob::Main, api::get_blob)
        .query(sync::get_latest_commit::Main, api::get_latest_commit)
        .query(sync::get_record::Main, api::get_sync_record)
        .query(sync::get_repo::Main, api::get_repo)
        .query(sync::get_repo_status::Main, api::get_repo_status)
        .query(sync::list_blobs::Main, api::list_blobs)
        .query(sync::list_repos::Main, api::list_repos)
        .subscription_frames(sync::subscribe_repos::Main, firehose::subscribe_repos)
        .check_output_for(sync::subscribe_repos::Main, false)
}

/// A method no route here serves, sent on where `atproto-proxy` says, by
/// GET or POST.
fn proxied() -> MethodRouter<Arc<Host>> {
    get(proxy::proxy).post(proxy::proxy)
}

/// An `/xrpc/` path that names no method by XRPC's rule: one segment, a
/// `#` in it say, proxied as any other; more, or none, not found.
async fn unnamed(State(host): State<Arc<Host>>, request: Request) -> Response {
    let rest = request.uri().path().strip_prefix("/xrpc/");
    let one = rest.is_some_and(|r| !r.is_empty() && !r.contains('/'));
    match one {
        true => proxied().call(request, host).await,
        false => StatusCode::NOT_FOUND.into_response(),
    }
}
