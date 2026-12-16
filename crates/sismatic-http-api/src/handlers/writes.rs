//! The write routes: six ways to spell an [`Intent`], one way to submit it —
//! addressed to a device or to a device group.
//!
//! Every path below is relative to the `/v1/writes` scope [`crate::startup`]
//! mounts them under.
//!
//! ```text
//! POST /devices/{id}/recording/start      begin a recording
//! POST /devices/{id}/recording/stop       end one
//! POST /devices/{id}/recording/pause      suspend one
//! POST /devices/{id}/reboot               restart the device
//! PUT  /devices/{id}/metadata/{field}     write a metadata register
//! PUT  /devices/{id}/settings/{field}     write a device setting
//!
//! POST /groups/{id}/recording/start       the same six, addressed to a
//! POST /groups/{id}/recording/stop        device group
//! POST /groups/{id}/recording/pause
//! POST /groups/{id}/reboot
//! PUT  /groups/{id}/metadata/{field}
//! PUT  /groups/{id}/settings/{field}
//!
//! GET  /devices/{id}/recording            the desired recording state and epoch
//! GET  /devices/{id}/history              every write this device was sent
//! GET  /groups/{id}/recording             every member's desired recording
//!                                         state, and the one they agree on
//! GET  /groups/{id}/history               the same, per member
//! GET  /{id}                              what became of one request
//! ```
//!
//! # Why "write" rather than "command"
//!
//! Two of the six verbs above are not commands. `SetMetadata` and
//! `SetSetting` write a register; only the recording trio and the reboot are a
//! `sismatic_core::protocol::instructions::commands::Command`, and that type
//! keeps the word because down there it means one thing. Up here the word had
//! been stretched to cover every accepted write, which left a caller reading
//! `GET .../commands` no way to tell whether the list it got back was the
//! device verbs or everything the device had been told. A *write* is any
//! row the outbox admitted; a *command* is one of four. [`WritesCatalog`]
//! is where both words appear side by side and the distinction is finally
//! visible: its `commands` list is the device verbs, and `metadata` and
//! `settings` are the rest of what a write can be.
//!
//! [`WritesCatalog`]: sismatic_api_types::WritesCatalog
//!
//! # One namespace, two spaces
//!
//! Devices and groups share one id namespace, and each URL space accepts only
//! its own kind. Every route here resolves its id through
//! [`target`](crate::handlers::target) first, so a group id under `/v1/writes/devices`
//! and a device id under `/v1/writes/groups` are both a `404` naming the URL that
//! would have worked.
//!
//! The `/groups` write routes are not a second code path for that: all twelve
//! funnel into one private [`submit`] over an already-resolved target list, so
//! there is still one path from an intent to a response, and the kind check is
//! the only thing that differs between them.
//!
//! The two status reads are why the split is a refusal rather than a fan-out.
//! The outbox keys its logs by *device*, so a group id on `GET
//! /v1/writes/devices/{id}/recording` took a default and reported `idle` at
//! epoch `0`, and on `GET /v1/writes/devices/{id}/history` an empty list —
//! for a device group whose members were mid-recording with a queue each.
//! Those were not answers about the group; they were answers about a device
//! that does not exist, and no wording of the documentation made them safe.
//! [`read_group_desired_recording_state`] and [`list_group_writes`] ask the
//! port the question it can actually answer, once per member.
//!
//! # Nothing here reaches a device
//!
//! Each write handler records an intent and answers `202 Accepted`;
//! `sismatic-intent-relay` contacts the device afterwards. The `202` is
//! therefore accurate rather than optimistic — the request *has* been accepted
//! and nothing *has* been attempted — and it is what lets this crate keep the
//! property its module docs claim: a handler that called `Device::run` would
//! need an `Instruction`, which lives in `sismatic-core`, which no front-end
//! may have a compile path to. The intent is a value built from `String`s, so
//! the seam holds.
//!
//! Every `202` carries a `Location: /v1/writes/{id}`, which is the route that
//! answers what happened.
//!
//! # Why six routes rather than one `POST /writes`
//!
//! One endpoint taking a polymorphic body would be fewer lines here and worse
//! everywhere else. The classification of metadata-versus-setting would move
//! from the URL into the body, so an access log would read `POST .../writes`
//! for a title edit and for a recording start alike; the generated OpenAPI
//! would have one operation with a `oneOf` body instead of six named ones; and
//! coarse authorization by path prefix — the cheapest way to let one credential
//! start recordings and another edit metadata — would stop being possible. The
//! `.wrap(YourAuthMiddleware::default())` placeholder in [`crate::startup`] is
//! what makes that last point concrete rather than hypothetical.
//!
//! The multiplication is in the URL space only: all twelve funnel into one
//! private [`submit`], so there is one path from an intent to a response.
//!
//! # `{field}` is a parameter, as on the read side
//!
//! A field added to core's `Register` or `Setting` catalog is writable here
//! with no code change in this crate, for the same reason as on the read
//! routes — see [`crate::handlers::reads`] for the full argument.
//!
//! Unlike the read routes, a write is admitted only for a name the catalog
//! lists. The composition root hands this crate the [`WritesCatalog`] it
//! serves at `GET /v1/writes`, and [`admit_field`] checks each metadata and
//! setting name against it before anything is recorded. Without that check a
//! misspelled name was accepted with a `202` and failed minutes later, when
//! `sismatic-intent-relay` dispatched it — a promise the outbox could never
//! keep, found only by polling. The check also refuses a name sent through the
//! wrong one of the two routes, because the split between them is
//! `sismatic-core`'s and the metadata route carries the recording freeze.
//!
//! The relay still refuses an unknown name at dispatch. That is now a second
//! line, reached only if the catalog this crate was given and the one the relay
//! translates with ever disagree.

use std::time::Duration;

use actix_web::{HttpResponse, web};
use serde::Deserialize;
// `ApiError` is named only by the `#[utoipa::path]` response attributes — the
// handlers return `ApiFailure` and let it render.
use sismatic_api_types::{
    Acceptance, ApiError, DeviceDesiredRecordingState, DeviceId, GroupDesiredRecordingState,
    GroupSummary, GroupWriteList, InstructionSummary, Intent, MemberDesiredRecordingState,
    MemberWrites, Rejection, WriteList, WriteRecord, WritesCatalog,
};
use sismatic_store::catalog::DeviceCatalog;
use sismatic_store::outbox::{BarrierPolicy, Submission, WriteLog, WriteSubmit};

use crate::handlers::error::ApiFailure;
use crate::handlers::reads::normalize_field;
use crate::handlers::target::{WRITES, group_members, reject_group};
use crate::stamp::Stamp;

/// The body of a metadata or setting write.
///
/// A single-field object rather than a bare JSON string, so the body is
/// self-describing and can gain a field later without becoming a different
/// media type. `{"value": "Week 4"}` also survives a value that is a number or
/// a boolean in the caller's language — every SIS write is text on the channel,
/// and the quoting says so.
///
/// Derived unconditionally, unlike the DTOs in `sismatic-api-types`: those are
/// shared with clients that have no use for utoipa, so their derive is behind a
/// feature. This body is this crate's own and this crate always builds the
/// document.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct ValueWrite {
    #[schema(example = "Week 4 — Lecture")]
    pub value: String,
}

/// The optional `Idempotency-Key` header.
///
/// An extractor rather than an `HttpRequest` read inside each handler, so the
/// header appears in each handler's signature — which is where a reader looks
/// to find out what a route consumes.
///
/// What it buys: a client whose `POST /recording/start` times out and is
/// retried gets the original `202` back instead of a `409 already_recording`
/// for a write it believes never landed. Scope is per device, so two
/// recorders may be started under one key.
pub struct IdempotencyKey(pub Option<String>);

impl actix_web::FromRequest for IdempotencyKey {
    type Error = actix_web::Error;
    type Future = std::future::Ready<Result<Self, Self::Error>>;

    /// Infallible: a missing or non-ASCII header is *no key*, not a bad
    /// request. Refusing the request would turn an unreadable optimisation into
    /// an outage.
    fn from_request(req: &actix_web::HttpRequest, _: &mut actix_web::dev::Payload) -> Self::Future {
        let key = req
            .headers()
            .get("Idempotency-Key")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        std::future::ready(Ok(IdempotencyKey(key)))
    }
}

/// Whether this intent needs the members of a group to act *together*.
///
/// The three lifecycle verbs do: a device group whose members start seconds
/// apart has produced takes that do not line up, which is the whole reason a
/// group is addressable as one thing. The two writes do not — setting the same
/// title on two devices is the same result whenever each one happens — so
/// batching
/// them would buy nothing and cost them a barrier they could time out against.
///
/// Wildcard-free, so a new [`Intent`] variant is a build error here until
/// someone decides which kind it is. That decision is not one a default should
/// make: guessing "no rendezvous" would silently ship a lifecycle verb that
/// stopped keeping a device group in step.
const fn needs_rendezvous(intent: &Intent) -> bool {
    match intent {
        Intent::StartRecording | Intent::StopRecording | Intent::PauseRecording => true,
        // A verb, but not one that gains from unison: nothing lines up across
        // two rebooted recorders, and a rendezvous would only expose each
        // member to a barrier timeout. Each reboots when its queue reaches it.
        Intent::Reboot => false,
        Intent::SetMetadata { .. } | Intent::SetSetting { .. } => false,
    }
}

/// The one path from an [`Intent`] to a response. Every route below is this
/// function plus an `Intent` constructor.
///
/// `target` is a device id or a group id — the two share one namespace, and
/// which it is decides only how many rows the submission expands into.
async fn submit(
    catalog: &dyn DeviceCatalog,
    port: &dyn WriteSubmit,
    stamp: &Stamp,
    targets: Vec<DeviceId>,
    group: Option<GroupSummary>,
    intent: Intent,
    idempotency_key: Option<String>,
) -> Result<HttpResponse, ApiFailure> {
    reject_disabled_field(catalog, &targets, &intent).await?;

    // `targets` is already expanded and `group` already resolved, by whichever
    // entry point enforced its own URL space. Expansion happens *there* rather
    // than at dispatch because admission is per device: a device group where one
    // member is already running and one is idle has to be decided against both
    // desired states, and only a submission naming both can be.
    let batch = group
        .as_ref()
        .filter(|_| needs_rendezvous(&intent) && targets.len() > 1)
        .map(|_| stamp.next().0);
    let barrier = group.as_ref().map(|group| BarrierPolicy {
        timeout: Duration::from_secs(group.barrier_timeout_secs),
        on_timeout: group.barrier,
    });

    let mut ids = Vec::with_capacity(targets.len());
    let mut at = None;
    for _ in &targets {
        let (id, minted_at) = stamp.next();
        ids.push(id);
        // One instant for the whole submission, not one per row: the members
        // were accepted together, and a barrier armed at the *first* id's
        // instant is the one an operator's stopwatch agrees with.
        at.get_or_insert(minted_at);
    }
    let at = at.expect("members is non-empty");

    let accepted: Acceptance = port
        .submit(Submission {
            ids,
            targets,
            // Only when the target *was* a group. A device-addressed request
            // that happens to name a member of one has not asked anything of
            // the device group, and filing an expectation against it would
            // report the other members as drifted for doing nothing wrong.
            group: group.as_ref().map(|group| group.id.clone()),
            batch,
            barrier,
            intent,
            at,
            idempotency_key,
        })
        .await?;

    let mut response = HttpResponse::Accepted();
    // Only when there is one write to point at. A group produced several, and
    // a header naming an arbitrary one of them would be worse than none — the
    // body carries every id.
    if let [only] = accepted.writes.as_slice() {
        response.insert_header(("Location", format!("/v1/writes/{}", only.id)));
    }
    Ok(response.json(accepted))
}

/// The field a write names, or `None` for one that names none.
///
/// The three recording verbs and the reboot are the `None` case, and deliberately so: a
/// `disabled_fields` entry may only name a *field* — something a read can ask
/// for or a write can address by name — and `STARTRECORDING` is a verb. A
/// deployment that wants a recorder to stop recording removes it from the fleet
/// rather than vetoing its verbs, which is why core's config layer refuses a
/// `Command` name in that list in the first place.
///
/// Wildcard-free, so a seventh [`Intent`] stops this compiling until someone has
/// decided whether it carries a field.
const fn field_of(intent: &Intent) -> Option<&String> {
    match intent {
        Intent::StartRecording
        | Intent::StopRecording
        | Intent::PauseRecording
        | Intent::Reboot => None,
        Intent::SetMetadata { field, .. } | Intent::SetSetting { field, .. } => Some(field),
    }
}

/// Refuse a metadata or setting name that the [`WritesCatalog`] does not list
/// on this route, with a `400` and nothing recorded.
///
/// A name matches its catalog entry by canonical spelling or by alias, both
/// folded the way `normalize_field` folds the path, so every spelling the relay
/// would accept is admitted here too. A name the *other* list holds gets its own
/// message naming the route that writes it: a metadata register sent to the
/// settings route would otherwise be a way around the recording freeze, and a
/// setting sent to the metadata route is a caller who picked the wrong URL.
///
/// Commands carry no name, so they pass.
fn admit_field(writes: &WritesCatalog, intent: &Intent) -> Result<(), ApiFailure> {
    let lists = |list: &[InstructionSummary], field: &str| {
        list.iter().any(|entry| {
            entry.name == field
                || entry
                    .aliases
                    .iter()
                    .any(|alias| normalize_field(alias) == field)
        })
    };
    let (field, own, other, kind, other_route) = match intent {
        Intent::SetMetadata { field, .. } => (
            field,
            &writes.metadata,
            &writes.settings,
            "metadata register",
            "settings",
        ),
        Intent::SetSetting { field, .. } => (
            field,
            &writes.settings,
            &writes.metadata,
            "device setting",
            "metadata",
        ),
        Intent::StartRecording
        | Intent::StopRecording
        | Intent::PauseRecording
        | Intent::Reboot => return Ok(()),
    };
    if lists(own, field) {
        return Ok(());
    }
    let message = if lists(other, field) {
        format!(
            "'{field}' is not a {kind}; write it through the {other_route} route \
             (`{other_route}/{field}`). Nothing was recorded."
        )
    } else {
        format!(
            "no {kind} named '{field}'; `GET /v1/writes` lists the names this route \
             accepts. Nothing was recorded."
        )
    };
    Err(ApiFailure::BadRequest(message))
}

/// Refuse the whole submission if any target declares this field switched off.
///
/// **All or nothing, across every member.** A group write that skipped the
/// members which disable the field would be a silent partial: the caller gets a
/// `202` naming fewer writes than there are members, and nothing in the response
/// says that a recorder was left out on purpose. That is the same failure
/// [`Barrier::FailBatch`] defaults against, arriving by a different route, and
/// the answer is the same — refuse, name the members, and let the caller address
/// the ones it meant individually.
///
/// Only the **declared** veto is consulted; see [`Rejection::FieldDisabled`] for
/// why the inferred one is not.
///
/// The field name needs no normalizing: the routes above put it through
/// `normalize_field` on the way into the [`Intent`], and a catalog's
/// `disabled_fields` is canonical because core's config layer canonicalized it
/// at load. Both sides are therefore already the spelling `Query::name` uses.
///
/// [`Barrier::FailBatch`]: sismatic_api_types::Barrier::FailBatch
async fn reject_disabled_field(
    catalog: &dyn DeviceCatalog,
    targets: &[DeviceId],
    intent: &Intent,
) -> Result<(), ApiFailure> {
    let Some(field) = field_of(intent) else {
        return Ok(());
    };

    let mut refusing = Vec::new();
    for target in targets {
        // A target absent from the catalog is not this function's problem: the
        // entry points already established every id resolves, and inventing a
        // refusal for one that does not would turn a `404` into a `409`.
        if let Some(device) = catalog.device(target).await
            && device.disabled_fields.iter().any(|name| name == field)
        {
            refusing.push(device.id);
        }
    }

    if refusing.is_empty() {
        return Ok(());
    }
    Err(ApiFailure::Rejected {
        rejection: Rejection::FieldDisabled,
        message: format!(
            "`{field}` is disabled in the devices file for {}; no part of this write was \
             recorded. Remove it from that device's `disabled_fields`, or address the \
             other devices individually.",
            refusing.join(", ")
        ),
    })
}

/// [`submit`] from a `/v1/writes/devices` route: the id must name a device, and one
/// write is recorded.
///
/// A group id is refused here rather than fanned out. It once *was* fanned out,
/// because `/v1/writes/devices/{id}` was the only way to address a device group, and
/// the two status routes below are why that stopped being tenable: they read an
/// outbox keyed by device, so a group id there reports an idle device that does
/// not exist. See [`crate::handlers::target`].
///
/// An id that names nothing is a `404` and not a `202`. The outbox holds what
/// was submitted and no list of what exists, so without this check it would
/// admit a write for a mistyped id against a desired state of `Idle` — a
/// promise that cannot be kept, which the caller discovers only by polling a
/// write that fails at dispatch, minutes later.
async fn submit_device(
    catalog: &dyn DeviceCatalog,
    port: &dyn WriteSubmit,
    stamp: &Stamp,
    device: DeviceId,
    group_route: &str,
    intent: Intent,
    idempotency_key: Option<String>,
) -> Result<HttpResponse, ApiFailure> {
    reject_group(catalog, &device, WRITES, group_route).await?;
    if catalog.device(&device).await.is_none() {
        return Err(ApiFailure::NotFound(format!(
            "no device '{device}' is configured"
        )));
    }

    // No group, so no rendezvous and no barrier: one device acting alone is
    // already in unison with itself.
    submit(
        catalog,
        port,
        stamp,
        vec![device],
        None,
        intent,
        idempotency_key,
    )
    .await
}

/// [`submit`] from a `/v1/writes/groups` route: the id must name a device group, and
/// one write per member is recorded.
///
/// The check is the whole difference between the two URL spaces. Without it
/// `/v1/writes/groups/atrium-101/recording/start` would start a single recorder and
/// answer `202`, which is a `/groups` route quietly doing a `/devices` route's
/// job — and the caller would have no way to notice, because the `202` body
/// looks the same either way.
///
/// `device_route` is the tail of the `/v1/writes/devices` route that does the same
/// thing, so a caller who reached for the wrong space is told which URL it
/// wanted rather than only that this one was wrong.
async fn submit_group(
    catalog: &dyn DeviceCatalog,
    port: &dyn WriteSubmit,
    stamp: &Stamp,
    group: DeviceId,
    device_route: &str,
    intent: Intent,
    idempotency_key: Option<String>,
) -> Result<HttpResponse, ApiFailure> {
    let targets = group_members(catalog, &group, WRITES, device_route).await?;
    // Resolved rather than re-derived: `group_members` already established that
    // this id names one, so the summary is present.
    let summary = catalog.group(&group).await;
    submit(
        catalog,
        port,
        stamp,
        targets,
        summary,
        intent,
        idempotency_key,
    )
    .await
}

/// `POST /v1/writes/devices/{id}/recording/start` — begin a recording on one
/// device.
#[utoipa::path(
    post,
    path = "/devices/{id}/recording/start",
    context_path = "/v1/writes",
    tag = "writes",
    params(
        ("id" = String, Path, description = "Device id, as configured on the write side."),
        ("Idempotency-Key" = Option<String>, Header,
         description = "Repeat this on a retry and the original write is returned \
             rather than a second recording started."),
    ),
    responses(
        (status = 202, description = "Recorded. No device has been contacted yet; \
             follow the `Location` header for the outcome.", body = Acceptance),
        (status = 409, description = "This device is already recording.", body = ApiError),
        (status = 404, description = "No device has this id, or the id names a \
             device group — which is refused here and carries the `/v1/writes/groups` URL \
             that does the same thing. The catalog is the configured set, so both \
             are claims about the devices file.",
         body = ApiError),
        (status = 500, description = "The storage backend failed.", body = ApiError),
    ),
)]
pub async fn start_recording(
    catalog: web::Data<dyn DeviceCatalog>,
    port: web::Data<dyn WriteSubmit>,
    stamp: web::Data<Stamp>,
    path: web::Path<String>,
    key: IdempotencyKey,
) -> Result<HttpResponse, ApiFailure> {
    submit_device(
        &**catalog,
        &**port,
        &stamp,
        path.into_inner(),
        "recording/start",
        Intent::StartRecording,
        key.0,
    )
    .await
}

/// `POST /v1/writes/devices/{id}/recording/stop` — end the recording in
/// progress on one device.
#[utoipa::path(
    post,
    path = "/devices/{id}/recording/stop",
    context_path = "/v1/writes",
    tag = "writes",
    params(
        ("id" = String, Path, description = "Device id."),
        ("Idempotency-Key" = Option<String>, Header, description = "See the start route."),
    ),
    responses(
        (status = 202, body = Acceptance),
        (status = 409, description = "No recording is in progress.", body = ApiError),
        (status = 404, description = "No device has this id, or the id names a \
             device group — which is refused here and carries the `/v1/writes/groups` URL \
             that does the same thing. The catalog is the configured set, so both \
             are claims about the devices file.",
         body = ApiError),
        (status = 500, description = "The storage backend failed.", body = ApiError),
    ),
)]
pub async fn stop_recording(
    catalog: web::Data<dyn DeviceCatalog>,
    port: web::Data<dyn WriteSubmit>,
    stamp: web::Data<Stamp>,
    path: web::Path<String>,
    key: IdempotencyKey,
) -> Result<HttpResponse, ApiFailure> {
    submit_device(
        &**catalog,
        &**port,
        &stamp,
        path.into_inner(),
        "recording/stop",
        Intent::StopRecording,
        key.0,
    )
    .await
}

/// `POST /v1/writes/devices/{id}/recording/pause` — suspend the recording in
/// progress on one device.
#[utoipa::path(
    post,
    path = "/devices/{id}/recording/pause",
    context_path = "/v1/writes",
    tag = "writes",
    params(
        ("id" = String, Path, description = "Device id."),
        ("Idempotency-Key" = Option<String>, Header, description = "See the start route."),
    ),
    responses(
        (status = 202, body = Acceptance),
        (status = 409, description = "Nothing is recording, or it is already paused.",
         body = ApiError),
        (status = 404, description = "No device has this id, or the id names a \
             device group — which is refused here and carries the `/v1/writes/groups` URL \
             that does the same thing. The catalog is the configured set, so both \
             are claims about the devices file.",
         body = ApiError),
        (status = 500, description = "The storage backend failed.", body = ApiError),
    ),
)]
pub async fn pause_recording(
    catalog: web::Data<dyn DeviceCatalog>,
    port: web::Data<dyn WriteSubmit>,
    stamp: web::Data<Stamp>,
    path: web::Path<String>,
    key: IdempotencyKey,
) -> Result<HttpResponse, ApiFailure> {
    submit_device(
        &**catalog,
        &**port,
        &stamp,
        path.into_inner(),
        "recording/pause",
        Intent::PauseRecording,
        key.0,
    )
    .await
}

/// `POST /v1/writes/devices/{id}/reboot` — restart one device.
///
/// Queues a reboot. The relay checks that no recording has started before
/// sending it. Once the device acknowledges, its SSH connection is discarded, so
/// the next exchange (a later write or a poll) dials a new session instead of
/// reusing the one the reboot ended.
#[utoipa::path(
    post,
    path = "/devices/{id}/reboot",
    context_path = "/v1/writes",
    tag = "writes",
    params(
        ("id" = String, Path, description = "Device id."),
        ("Idempotency-Key" = Option<String>, Header, description = "See the start route."),
    ),
    responses(
        (status = 202, description = "Queued, not rebooted: no device has been contacted \
             yet. The device drops its SSH session as it restarts and is unreachable \
             until it has booted. A reboot is attempted once and never retried, because \
             a lost acknowledgement most likely means the device did reboot — so a \
             `failed` outcome means *unconfirmed*, not *did not happen*.",
         body = Acceptance),
        (status = 409, description = "A recording is in progress \
             (`recording_in_progress`). Stop it first; a reboot would end the take.",
         body = ApiError),
        (status = 404, description = "No device has this id, or the id names a \
             device group — which is refused here and carries the `/v1/writes/groups` URL \
             that does the same thing. The catalog is the configured set, so both \
             are claims about the devices file.",
         body = ApiError),
        (status = 500, description = "The storage backend failed.", body = ApiError),
    ),
)]
pub async fn reboot(
    catalog: web::Data<dyn DeviceCatalog>,
    port: web::Data<dyn WriteSubmit>,
    stamp: web::Data<Stamp>,
    path: web::Path<String>,
    key: IdempotencyKey,
) -> Result<HttpResponse, ApiFailure> {
    submit_device(
        &**catalog,
        &**port,
        &stamp,
        path.into_inner(),
        "reboot",
        Intent::Reboot,
        key.0,
    )
    .await
}

/// `PUT /v1/writes/devices/{id}/metadata/{field}` — write one metadata
/// register, which is refused while a recording is in progress.
#[utoipa::path(
    put,
    path = "/devices/{id}/metadata/{field}",
    context_path = "/v1/writes",
    tag = "writes",
    params(
        ("id" = String, Path, description = "Device id."),
        ("field" = String, Path, example = "TITLE",
         description = "Metadata register name. Case-insensitive, and `-` is read as \
             `_`, as on the read routes."),
        ("Idempotency-Key" = Option<String>, Header, description = "See the start route."),
    ),
    request_body = ValueWrite,
    responses(
        (status = 202, body = Acceptance),
        (status = 400, description = "The catalog at `GET /v1/writes` does not list \
             this name on this route — misspelled, or a name the other of the \
             `metadata` and `settings` routes writes. Nothing is recorded.",
         body = ApiError),
        (status = 409, description = "A recording is in progress, so this device's \
             metadata is sealed for the current epoch. Stop the recording, or write \
             the field before the next one starts.", body = ApiError),
        (status = 404, description = "No device has this id, or the id names a \
             device group — which is refused here and carries the `/v1/writes/groups` URL \
             that does the same thing. The catalog is the configured set, so both \
             are claims about the devices file.",
         body = ApiError),
        (status = 500, description = "The storage backend failed.", body = ApiError),
    ),
)]
pub async fn set_metadata(
    catalog: web::Data<dyn DeviceCatalog>,
    writes: web::Data<WritesCatalog>,
    port: web::Data<dyn WriteSubmit>,
    stamp: web::Data<Stamp>,
    path: web::Path<(String, String)>,
    body: web::Json<ValueWrite>,
    key: IdempotencyKey,
) -> Result<HttpResponse, ApiFailure> {
    let (device, field) = path.into_inner();
    let intent = Intent::SetMetadata {
        // The same normalization the read routes apply, so `metadata/title`,
        // `metadata/TITLE` and `metadata/Title` name one register — and so the
        // name that reaches the catalog is the canonical spelling it lists.
        field: normalize_field(&field),
        value: body.into_inner().value,
    };
    admit_field(&writes, &intent)?;
    let group_route = format!("metadata/{field}");
    submit_device(
        &**catalog,
        &**port,
        &stamp,
        device,
        &group_route,
        intent,
        key.0,
    )
    .await
}

/// `PUT /v1/writes/devices/{id}/settings/{field}` — write one device setting,
/// which is accepted in every desired recording state.
#[utoipa::path(
    put,
    path = "/devices/{id}/settings/{field}",
    context_path = "/v1/writes",
    tag = "writes",
    params(
        ("id" = String, Path, description = "Device id."),
        ("field" = String, Path, example = "TIMEZONE",
         description = "Device setting name, normalized as above."),
        ("Idempotency-Key" = Option<String>, Header, description = "See the start route."),
    ),
    request_body = ValueWrite,
    responses(
        (status = 202, description = "Recorded. Settings carry no recording freeze, so \
             this is accepted in every desired_recording_state.", body = Acceptance),
        (status = 400, description = "The catalog at `GET /v1/writes` does not list \
             this name on this route — misspelled, or a name the other of the \
             `metadata` and `settings` routes writes. Nothing is recorded.",
         body = ApiError),
        (status = 404, description = "No device has this id, or the id names a \
             device group — which is refused here and carries the `/v1/writes/groups` URL \
             that does the same thing. The catalog is the configured set, so both \
             are claims about the devices file.",
         body = ApiError),
        (status = 500, description = "The storage backend failed.", body = ApiError),
    ),
)]
pub async fn set_setting(
    catalog: web::Data<dyn DeviceCatalog>,
    writes: web::Data<WritesCatalog>,
    port: web::Data<dyn WriteSubmit>,
    stamp: web::Data<Stamp>,
    path: web::Path<(String, String)>,
    body: web::Json<ValueWrite>,
    key: IdempotencyKey,
) -> Result<HttpResponse, ApiFailure> {
    let (device, field) = path.into_inner();
    let intent = Intent::SetSetting {
        field: normalize_field(&field),
        value: body.into_inner().value,
    };
    admit_field(&writes, &intent)?;
    let group_route = format!("settings/{field}");
    submit_device(
        &**catalog,
        &**port,
        &stamp,
        device,
        &group_route,
        intent,
        key.0,
    )
    .await
}

/// `GET /v1/writes/{id}` — what became of one submitted write.
///
/// Write ids are globally unique, so no device or group is needed to address one.
#[utoipa::path(
    get,
    path = "/{id}",
    context_path = "/v1/writes",
    tag = "writes",
    params(("id" = String, Path, description = "Write id, as returned by a 202.")),
    responses(
        (status = 200, description = "The write and its current status.",
         body = WriteRecord),
        (status = 404, description = "No write has this id. Unlike the reads \
             routes' 404, this one *is* a claim about existence: an id is only ever \
             minted by an accepted submission.", body = ApiError),
        (status = 500, description = "The storage backend failed.", body = ApiError),
    ),
)]
pub async fn read_write(
    log: web::Data<dyn WriteLog>,
    path: web::Path<String>,
) -> Result<web::Json<WriteRecord>, ApiFailure> {
    let id = path.into_inner();
    log.write(id.clone())
        .await?
        .map(web::Json)
        .ok_or_else(|| ApiFailure::NotFound(format!("no write '{id}'")))
}

/// `GET /v1/writes/devices/{id}/recording` — the write side's desired
/// recording state and epoch.
///
/// This is what the outbox intends, and it changes as soon as a start is
/// accepted, before the device is contacted. What the device last reported is at
/// `GET /v1/reads/devices/{id}/fields/RUNNING_STATE`.
#[utoipa::path(
    get,
    path = "/devices/{id}/recording",
    context_path = "/v1/writes",
    tag = "writes",
    params(("id" = String, Path, description = "Device id.")),
    responses(
        (status = 200, description = "The recording state the write side has accepted, \
             and the epoch of the current or next recording. An unknown device reports `idle` \
             at epoch 0 — the outbox holds what was submitted and no catalog of what \
             exists.", body = DeviceDesiredRecordingState),
        (status = 404, description = "This id names a device group. The outbox keys \
             its logs by device, so this route would report `idle` at epoch 0 for a \
             group whose members are recording; `/v1/writes/groups/{id}/recording` is the \
             answer.", body = ApiError),
        (status = 500, description = "The storage backend failed.", body = ApiError),
    ),
)]
pub async fn read_desired_recording_state(
    catalog: web::Data<dyn DeviceCatalog>,
    log: web::Data<dyn WriteLog>,
    path: web::Path<String>,
) -> Result<web::Json<DeviceDesiredRecordingState>, ApiFailure> {
    let device = path.into_inner();
    // The route that made the refusal necessary. The outbox has no log under a
    // group id, so without this it answers `idle` at epoch 0 for a device group
    // whose members are recording — see `crate::handlers::target`.
    reject_group(&**catalog, &device, WRITES, "recording").await?;
    Ok(web::Json(log.desired_recording_state(device).await?))
}

/// `GET /v1/writes/devices/{id}/history` — everything this device has been
/// asked to do, newest first.
#[utoipa::path(
    get,
    path = "/devices/{id}/history",
    context_path = "/v1/writes",
    tag = "writes",
    params(("id" = String, Path, description = "Device id.")),
    responses(
        (status = 200, description = "Every write recorded for this device — lifecycle, \
             metadata and settings alike — newest first. An unknown device yields an \
             empty list.", body = WriteList),
        (status = 404, description = "This id names a device group, whose members each \
             hold their own queue; `/v1/writes/groups/{id}/history` is the answer.",
         body = ApiError),
        (status = 500, description = "The storage backend failed.", body = ApiError),
    ),
)]
pub async fn list_writes(
    catalog: web::Data<dyn DeviceCatalog>,
    log: web::Data<dyn WriteLog>,
    path: web::Path<String>,
) -> Result<web::Json<WriteList>, ApiFailure> {
    let device = path.into_inner();
    // As on the recording route: a group id has no log, so the honest answer is a
    // redirection rather than an empty list.
    reject_group(&**catalog, &device, WRITES, "history").await?;
    let writes = log.writes_for(device).await?;
    Ok(web::Json(WriteList { writes }))
}

// ---- the same five verbs, addressed to a device group ---------------------

/// `POST /v1/writes/groups/{id}/recording/start` — begin a recording on every
/// member, under a rendezvous.
#[utoipa::path(
    post,
    path = "/groups/{id}/recording/start",
    context_path = "/v1/writes",
    tag = "writes",
    params(
        ("id" = String, Path, description = "Device group id, as written in the devices file."),
        ("Idempotency-Key" = Option<String>, Header,
         description = "Repeat this on a retry and the original writes are returned \
             rather than a second recording started. Scoped to the group's first \
             member, so one key answers for the whole submission."),
    ),
    responses(
        (status = 202, description = "Recorded, one write per member. The three \
             lifecycle verbs are expanded under a rendezvous, so `batch` is set and no \
             member is dispatched until every one is ready.", body = Acceptance),
        (status = 409, description = "One member refused, so the whole submission was \
             refused and nothing was recorded — admission is across every member at \
             once. The body names the member and its desired recording state.",
         body = ApiError),
        (status = 404, description = "No device group has this id. A device id here is \
             this same 404, with the `/v1/writes/devices` URL that would have worked.",
         body = ApiError),
        (status = 500, description = "The storage backend failed.", body = ApiError),
    ),
)]
pub async fn start_group_recording(
    catalog: web::Data<dyn DeviceCatalog>,
    port: web::Data<dyn WriteSubmit>,
    stamp: web::Data<Stamp>,
    path: web::Path<String>,
    key: IdempotencyKey,
) -> Result<HttpResponse, ApiFailure> {
    submit_group(
        &**catalog,
        &**port,
        &stamp,
        path.into_inner(),
        "recording/start",
        Intent::StartRecording,
        key.0,
    )
    .await
}

/// `POST /v1/writes/groups/{id}/recording/stop` — end every member's
/// recording, under a rendezvous.
#[utoipa::path(
    post,
    path = "/groups/{id}/recording/stop",
    context_path = "/v1/writes",
    tag = "writes",
    params(
        ("id" = String, Path, description = "Device group id."),
        ("Idempotency-Key" = Option<String>, Header, description = "See the start route."),
    ),
    responses(
        (status = 202, body = Acceptance),
        (status = 409, description = "A member has no recording in progress, so the \
             whole submission was refused.", body = ApiError),
        (status = 404, description = "No device group has this id.", body = ApiError),
        (status = 500, description = "The storage backend failed.", body = ApiError),
    ),
)]
pub async fn stop_group_recording(
    catalog: web::Data<dyn DeviceCatalog>,
    port: web::Data<dyn WriteSubmit>,
    stamp: web::Data<Stamp>,
    path: web::Path<String>,
    key: IdempotencyKey,
) -> Result<HttpResponse, ApiFailure> {
    submit_group(
        &**catalog,
        &**port,
        &stamp,
        path.into_inner(),
        "recording/stop",
        Intent::StopRecording,
        key.0,
    )
    .await
}

/// `POST /v1/writes/groups/{id}/recording/pause` — suspend every member's
/// recording, under a rendezvous.
#[utoipa::path(
    post,
    path = "/groups/{id}/recording/pause",
    context_path = "/v1/writes",
    tag = "writes",
    params(
        ("id" = String, Path, description = "Device group id."),
        ("Idempotency-Key" = Option<String>, Header, description = "See the start route."),
    ),
    responses(
        (status = 202, body = Acceptance),
        (status = 409, description = "A member is not recording, or is already paused.",
         body = ApiError),
        (status = 404, description = "No device group has this id.", body = ApiError),
        (status = 500, description = "The storage backend failed.", body = ApiError),
    ),
)]
pub async fn pause_group_recording(
    catalog: web::Data<dyn DeviceCatalog>,
    port: web::Data<dyn WriteSubmit>,
    stamp: web::Data<Stamp>,
    path: web::Path<String>,
    key: IdempotencyKey,
) -> Result<HttpResponse, ApiFailure> {
    submit_group(
        &**catalog,
        &**port,
        &stamp,
        path.into_inner(),
        "recording/pause",
        Intent::PauseRecording,
        key.0,
    )
    .await
}

/// `POST /v1/writes/groups/{id}/reboot` — restart every member, with no
/// rendezvous.
#[utoipa::path(
    post,
    path = "/groups/{id}/reboot",
    context_path = "/v1/writes",
    tag = "writes",
    params(
        ("id" = String, Path, description = "Device group id."),
        ("Idempotency-Key" = Option<String>, Header, description = "See the start route."),
    ),
    responses(
        (status = 202, description = "Queued, one write per member, *without* a \
             rendezvous: rebooting in unison buys nothing, so `batch` is null and each \
             member reboots when its own queue reaches it. Each is attempted once and \
             never retried; see the device route.", body = Acceptance),
        (status = 409, description = "A member has a recording in progress \
             (`recording_in_progress`), so the whole submission was refused rather than \
             rebooting the members that happened to be idle.", body = ApiError),
        (status = 404, description = "No device group has this id.", body = ApiError),
        (status = 500, description = "The storage backend failed.", body = ApiError),
    ),
)]
pub async fn reboot_group(
    catalog: web::Data<dyn DeviceCatalog>,
    port: web::Data<dyn WriteSubmit>,
    stamp: web::Data<Stamp>,
    path: web::Path<String>,
    key: IdempotencyKey,
) -> Result<HttpResponse, ApiFailure> {
    submit_group(
        &**catalog,
        &**port,
        &stamp,
        path.into_inner(),
        "reboot",
        Intent::Reboot,
        key.0,
    )
    .await
}

/// `PUT /v1/writes/groups/{id}/metadata/{field}` — write one metadata
/// register on every member, with no rendezvous.
#[utoipa::path(
    put,
    path = "/groups/{id}/metadata/{field}",
    context_path = "/v1/writes",
    tag = "writes",
    params(
        ("id" = String, Path, description = "Device group id."),
        ("field" = String, Path, example = "TITLE",
         description = "Metadata register name, normalized as on the read routes."),
        ("Idempotency-Key" = Option<String>, Header, description = "See the start route."),
    ),
    request_body = ValueWrite,
    responses(
        (status = 202, description = "Recorded, one write per member. Expanded \
             *without* a rendezvous: writing the same title to two recorders is the \
             same result whenever each one happens, so `batch` is null and no member \
             waits on a barrier it has no use for.", body = Acceptance),
        (status = 400, description = "The catalog at `GET /v1/writes` does not list \
             this name on this route — misspelled, or a name the other of the \
             `metadata` and `settings` routes writes. Nothing is recorded.",
         body = ApiError),
        (status = 409, description = "A member has a recording in progress, so its \
             metadata is sealed — and the whole submission is refused rather than \
             leaving the group half-written.", body = ApiError),
        (status = 404, description = "No device group has this id.", body = ApiError),
        (status = 500, description = "The storage backend failed.", body = ApiError),
    ),
)]
pub async fn set_group_metadata(
    catalog: web::Data<dyn DeviceCatalog>,
    writes: web::Data<WritesCatalog>,
    port: web::Data<dyn WriteSubmit>,
    stamp: web::Data<Stamp>,
    path: web::Path<(String, String)>,
    body: web::Json<ValueWrite>,
    key: IdempotencyKey,
) -> Result<HttpResponse, ApiFailure> {
    let (group, field) = path.into_inner();
    let intent = Intent::SetMetadata {
        field: normalize_field(&field),
        value: body.into_inner().value,
    };
    admit_field(&writes, &intent)?;
    let device_route = format!("metadata/{field}");
    submit_group(
        &**catalog,
        &**port,
        &stamp,
        group,
        &device_route,
        intent,
        key.0,
    )
    .await
}

/// `PUT /v1/writes/groups/{id}/settings/{field}` — write one setting on every
/// member, with no rendezvous.
#[utoipa::path(
    put,
    path = "/groups/{id}/settings/{field}",
    context_path = "/v1/writes",
    tag = "writes",
    params(
        ("id" = String, Path, description = "Device group id."),
        ("field" = String, Path, example = "TIMEZONE",
         description = "Device setting name, normalized as on the read routes."),
        ("Idempotency-Key" = Option<String>, Header, description = "See the start route."),
    ),
    request_body = ValueWrite,
    responses(
        (status = 202, description = "Recorded, one write per member. Settings carry \
             no recording freeze and no rendezvous, so this is accepted in every \
             desired_recording_state.", body = Acceptance),
        (status = 400, description = "The catalog at `GET /v1/writes` does not list \
             this name on this route — misspelled, or a name the other of the \
             `metadata` and `settings` routes writes. Nothing is recorded.",
         body = ApiError),
        (status = 404, description = "No device group has this id.", body = ApiError),
        (status = 500, description = "The storage backend failed.", body = ApiError),
    ),
)]
pub async fn set_group_setting(
    catalog: web::Data<dyn DeviceCatalog>,
    writes: web::Data<WritesCatalog>,
    port: web::Data<dyn WriteSubmit>,
    stamp: web::Data<Stamp>,
    path: web::Path<(String, String)>,
    body: web::Json<ValueWrite>,
    key: IdempotencyKey,
) -> Result<HttpResponse, ApiFailure> {
    let (group, field) = path.into_inner();
    let intent = Intent::SetSetting {
        field: normalize_field(&field),
        value: body.into_inner().value,
    };
    admit_field(&writes, &intent)?;
    let device_route = format!("settings/{field}");
    submit_group(
        &**catalog,
        &**port,
        &stamp,
        group,
        &device_route,
        intent,
        key.0,
    )
    .await
}

/// `GET /v1/writes/groups/{id}/recording` — every member's desired recording
/// state, and the one they agree on.
///
/// `desired_recording_state` is `null` when the members differ, as when a start
/// reached only some of them. Epochs stay per member; see
/// [`GroupDesiredRecordingState::members`].
#[utoipa::path(
    get,
    path = "/groups/{id}/recording",
    context_path = "/v1/writes",
    tag = "writes",
    params(("id" = String, Path, description = "Device group id.")),
    responses(
        (status = 200, description = "Every member's accepted recording state and \
             epoch, plus the state they agree on — `null` when they do not. This is what the \
             *outbox* accepted, which moves before any device is contacted; the \
             group's `RUNNING_STATE` field is what the members reported.",
         body = GroupDesiredRecordingState),
        (status = 404, description = "No device group has this id.", body = ApiError),
        (status = 500, description = "The storage backend failed.", body = ApiError),
    ),
)]
pub async fn read_group_desired_recording_state(
    catalog: web::Data<dyn DeviceCatalog>,
    log: web::Data<dyn WriteLog>,
    path: web::Path<String>,
) -> Result<web::Json<GroupDesiredRecordingState>, ApiFailure> {
    let group = path.into_inner();
    let member_ids = group_members(&**catalog, &group, WRITES, "recording").await?;

    Ok(web::Json(
        group_desired_recording_state(&**log, group, member_ids).await?,
    ))
}

/// Every member's desired recording state, and the one they agree on.
///
/// The body of [`read_group_desired_recording_state`], lifted out so the reads
/// side can report the rolled-up value beside a group's drift verdict — see
/// [`group_reads::group_state_of`]. Shared for the reason that assembly is:
/// "what this device group is supposed to be doing" must not be one thing under
/// `/v1/writes` and another under `/v1/reads`, and two folds over the same
/// port are exactly how that happens.
///
/// The caller resolves the members, because the two scopes reach this with a
/// membership list already in hand and would otherwise ask the catalog twice.
///
/// [`group_reads::group_state_of`]: crate::handlers::group_reads::group_state_of
pub(crate) async fn group_desired_recording_state(
    log: &dyn WriteLog,
    group: String,
    member_ids: Vec<DeviceId>,
) -> Result<GroupDesiredRecordingState, ApiFailure> {
    let mut members = Vec::with_capacity(member_ids.len());
    for device in member_ids {
        let recording = log.desired_recording_state(device.clone()).await?;
        members.push(MemberDesiredRecordingState {
            device,
            desired_recording_state: recording.desired_recording_state,
            epoch: recording.epoch,
        });
    }

    // `None` for an empty group as well as for a divided one: there is no state
    // every member is in when there is no member.
    let desired_recording_state = members
        .first()
        .map(|first| first.desired_recording_state)
        .filter(|desired| {
            members
                .iter()
                .all(|m| m.desired_recording_state == *desired)
        });

    Ok(GroupDesiredRecordingState {
        group,
        desired_recording_state,
        members,
    })
}

/// `GET /v1/writes/groups/{id}/history` — what each member has been asked to
/// do, newest first within each member.
///
/// One list per member rather than one merged list, since submissions can share
/// an instant. A row's `batch` ties together the per-member writes of one group
/// request.
#[utoipa::path(
    get,
    path = "/groups/{id}/history",
    context_path = "/v1/writes",
    tag = "writes",
    params(("id" = String, Path, description = "Device group id.")),
    responses(
        (status = 200, description = "One write list per member, newest first, in \
             configured order. A member that has been asked nothing carries an empty \
             list rather than being omitted.", body = GroupWriteList),
        (status = 404, description = "No device group has this id.", body = ApiError),
        (status = 500, description = "The storage backend failed.", body = ApiError),
    ),
)]
pub async fn list_group_writes(
    catalog: web::Data<dyn DeviceCatalog>,
    log: web::Data<dyn WriteLog>,
    path: web::Path<String>,
) -> Result<web::Json<GroupWriteList>, ApiFailure> {
    let group = path.into_inner();
    let member_ids = group_members(&**catalog, &group, WRITES, "history").await?;

    let mut members = Vec::with_capacity(member_ids.len());
    for device in member_ids {
        let writes = log.writes_for(device.clone()).await?;
        members.push(MemberWrites { device, writes });
    }

    Ok(web::Json(GroupWriteList { group, members }))
}
