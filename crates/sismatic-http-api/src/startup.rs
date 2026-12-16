//! Assembling the application: routes, shared state, and the socket it is
//! served on.
//!
//! [`run`] is deliberately *not* `async` and deliberately does not await the
//! server it builds. It returns the running [`Server`] to its caller, who decides
//! what to do with it — the composition root awaits it alongside a shutdown
//! signal, an integration test spawns it and then talks to it over a socket.
//! Awaiting inside would make the two indistinguishable and the second
//! impossible: a test that called a `run` which only returns when the server
//! stops would hang before it could issue a request.
//!
//! For the same reason the [`TcpListener`] is an argument rather than a host and
//! a port. Binding is the caller's step, so the caller is the one holding the
//! socket and can ask it what it bound to. That is what makes `127.0.0.1:0` —
//! "any free port", the kernel picks — usable in a test: bind, read
//! `local_addr()`, hand the listener over, then address the port the kernel
//! chose. Tests therefore never race each other for a fixed port and never need
//! one reserved for them.

use std::net::TcpListener;

use actix_web::dev::Server;
use actix_web::{App, HttpResponse, HttpServer, web};
use sismatic_api_types::{ApiError, ErrorCode, FieldCatalog, WritesCatalog};
use sismatic_store::catalog::{DeviceCatalog, DynDeviceCatalog};
use sismatic_store::group::{DynGroupState, GroupState};
use sismatic_store::outbox::{DynWriteLog, DynWriteSubmit, WriteLog, WriteSubmit};
use sismatic_store::status::{DeviceStatus, DynDeviceStatus};
use sismatic_store::{DynReadStore, ReadStore};

use crate::config::{DynLiveConfig, LiveConfig};
use crate::handlers::target::{CONFIG, INVENTORY, READS, WRITES};
use crate::handlers::{
    add_device, add_group, export_config, field_catalog, field_history, group_field_history,
    list_devices, list_fields, list_fleet, list_fleet_groups, list_group_fields, list_group_writes,
    list_groups, list_writes, patch_config, pause_group_recording, pause_recording, read_config,
    read_desired_recording_state, read_device, read_field, read_group,
    read_group_desired_recording_state, read_group_field, read_write, reboot, reboot_group,
    reload_config, remove_device, remove_group, replace_device, replace_group, reset_config,
    set_group_metadata, set_group_setting, set_metadata, set_setting, start_group_recording,
    start_recording, stop_group_recording, stop_recording, writes_catalog,
};
use crate::health_check;
use crate::inventory::{DynLiveInventory, LiveInventory};
use crate::openapi::{
    Docs, OPENAPI_JSON_PATH, SCALAR_JS_PATH, SCALAR_UI_PATH, openapi_json, scalar_js, scalar_ui,
};
use crate::stamp::Stamp;
use crate::ui::Mount;

/// The collaborators the application is assembled over.
///
/// A struct rather than nine positional arguments, and the reason is not only
/// that nine of them is where a caller starts passing the catalog where the
/// status port goes. Four of these are trait objects the composition root
/// builds from *one* value — the outbox is `submit`, `log` and `group_state` at
/// once — so at the call site they are six `Arc::new(x.clone())`s of two
/// distinguishable things. Named fields make a mis-wiring a field name that
/// does not exist; positions make it a server that answers plausible nonsense.
///
/// Every *port* here is a `dyn` handle rather than a concrete adapter, which is
/// what keeps this crate unable to name a `MemoryStore` — or a `Registry` behind
/// it.
///
/// The last two fields are not ports and are deliberately not dressed as ones.
/// They carry `sismatic-core`'s instruction catalog, which is a table the
/// compiler wrote: there is no lookup to perform, no I/O to fail, and no second
/// implementation an installation could ever want. A trait over it would be
/// ceremony around a constant. What they share with the ports is the property
/// that matters — the value crosses the seam as a DTO, so this crate learns
/// *which names exist* without acquiring a compile path to the enum they came
/// from.
pub struct Ports {
    /// Reading what the sync side persisted. Never a
    /// [`WriteStore`](sismatic_store::WriteStore).
    pub store: DynReadStore,
    /// What the server was configured with — the only authority on whether an
    /// id exists.
    pub catalog: DynDeviceCatalog,
    /// Live connection state, read from the running registry without dialing.
    pub status: DynDeviceStatus,
    /// Appending an intent. The one write verb the HTTP surface has.
    pub submit: DynWriteSubmit,
    /// Reading what was appended. No `WriteDrain` beside it, deliberately.
    pub log: DynWriteLog,
    /// Reading what each device group was last told to be. Read-only by
    /// construction — see [`run`].
    pub group_state: DynGroupState,
    /// The server's own settings, read and changed while it runs.
    ///
    /// The one port here that is not the store's, and the one whose adapter can
    /// only be the composition root: what is behind it holds the resolved
    /// config, the channels the poll loops read their schedule from, and the
    /// file the whole document came from. See [`crate::config`].
    pub config: DynLiveConfig,
    /// The configured device set, changed while the server runs.
    ///
    /// The second port whose adapter can only be the composition root, and kept
    /// apart from [`catalog`](Self::catalog) deliberately: that one answers what
    /// exists and every read route holds it, this one changes what exists and
    /// one scope does. See [`crate::inventory`].
    pub inventory: DynLiveInventory,
    /// Every field a read can be asked for, projected from core's query
    /// catalog. Served by `GET /v1/reads`.
    pub fields: FieldCatalog,
    /// Every name a write can address, projected from core's command, register
    /// and setting catalogs. Served by `GET /v1/writes`.
    pub writes: WritesCatalog,
}

/// Build the application over its [`Ports`], serve it on `listener`, and hand
/// the running server back.
///
/// Fails only if the listener cannot be turned into a serving socket; every
/// later failure belongs to the returned [`Server`], which resolves when it
/// stops.
///
/// # What the argument list narrows
///
/// Seven capabilities, each the smallest one its handlers need. `submit` may
/// append an intent and nothing else — it cannot dispatch one, settle one, or
/// touch a read. There is deliberately no `WriteDrain` here: draining is
/// `sismatic-intent-relay`'s, and a handler that could claim a write could
/// reorder a device's queue. And still no [`WriteStore`], so the reads
/// routes remain unable to write no matter what they ask for.
///
/// [`Ports::config`] is the one that is not narrower than what is behind it,
/// and the one whose docs say why: reading the settings and changing them are
/// both the config scope's, no other holder wants half, and a second trait over
/// one struct would be ceremony. What it *is* narrowed against is the shape of a
/// change — a patch, never a whole document — so "leave this alone" stays
/// sayable. See [`crate::config`].
///
/// [`Ports::group_state`] is the newest and the narrowest: it can *read* what a
/// device group was told and cannot record it. Recording happens inside
/// `submit`, atomically with the admission it describes, which is why there is
/// no write half to hand over — a handler able to set an expectation directly
/// could claim a device group had been asked for something no write was ever
/// queued for.
///
/// That is the same narrowing the read side already relied on, extended rather
/// than relaxed: the write side still has exactly one verb, and it is one that
/// records a request rather than performs it.
///
/// The two catalogs beside them narrow nothing, because there is nothing there
/// to narrow: they are constants, and a handler holding one can do exactly what
/// a reader of this file can — say which names exist.
///
/// [`WriteStore`]: sismatic_store::WriteStore
pub fn run(listener: TcpListener, ports: Ports, stamp: Stamp) -> Result<Server, std::io::Error> {
    serve(
        Listeners {
            tcp: listener,
            #[cfg(unix)]
            unix: None,
        },
        ports,
        stamp,
    )
}

/// The sockets one application is served on: always a TCP listener, and on
/// Unix a socket listener beside it when the deployment asked for one.
///
/// One application on both, not one per socket: a client on the socket and a
/// client on the port see the same routes over the same ports, so neither can
/// reach anything the other cannot. Both are bound by the caller, for the
/// reason the module docs give for the TCP one.
#[derive(Debug)]
pub struct Listeners {
    pub tcp: TcpListener,
    #[cfg(unix)]
    pub unix: Option<std::os::unix::net::UnixListener>,
}

/// [`run`] over every listener in `listeners`.
///
/// # Errors
///
/// As [`run`]: only a listener that cannot be turned into a serving socket.
pub fn serve(listeners: Listeners, ports: Ports, stamp: Stamp) -> Result<Server, std::io::Error> {
    let Ports {
        store,
        catalog,
        status,
        submit,
        log,
        group_state,
        config,
        inventory,
        fields,
        writes,
    } = ports;

    // Adopt the caller's `Arc` instead of wrapping it: `Data::new` would give
    // handlers an `Arc<Arc<dyn ReadStore>>` to dereference twice, and would make
    // the type say the API owns a store rather than shares one.
    let store: web::Data<dyn ReadStore> = web::Data::from(store);
    let catalog: web::Data<dyn DeviceCatalog> = web::Data::from(catalog);
    let status: web::Data<dyn DeviceStatus> = web::Data::from(status);
    let submit: web::Data<dyn WriteSubmit> = web::Data::from(submit);
    let log: web::Data<dyn WriteLog> = web::Data::from(log);
    let group_state: web::Data<dyn GroupState> = web::Data::from(group_state);
    let config: web::Data<dyn LiveConfig> = web::Data::from(config);
    let inventory: web::Data<dyn LiveInventory> = web::Data::from(inventory);
    // `Data::new` here and not `Data::from`: the stamp arrives owned, because
    // the composition root has no reason to keep a handle to it. The two
    // instruction catalogs arrive owned for the same reason — they are values
    // the root built and handed over, not objects it shares.
    let stamp = web::Data::new(stamp);
    let fields = web::Data::new(fields);
    let writes = web::Data::new(writes);

    // Built once and cloned per worker, for the same reason the store handle is:
    // the docs are identical on every worker, and assembling them inside the
    // closure would rebuild the whole thing — document, page and a four-megabyte
    // bundle — once per thread at startup.
    let docs = web::Data::new(Docs::render());

    // Built here for the same reason, and for one more: with the `ui` feature on
    // this holds the whole frontend, so rendering it inside the closure would
    // rebuild the asset table — a `HashMap` over every file vite emitted — once
    // per worker thread at startup. With the feature off it is a unit struct and
    // the two lines below compile to nothing.
    let ui = Mount::render();

    let server = HttpServer::new(move || {
        // Run once per worker thread, so everything captured here is cloned per
        // worker — hence the `Data` handle built *outside* the closure. Building
        // it inside would give each worker its own store.
        App::new()
            // Every route that takes a body shares one refusal, and it is the
            // error envelope rather than actix's plain text. Without this a
            // malformed body is the only failure in the whole API that answers
            // something a client cannot parse — so a caller handling errors
            // uniformly has to special-case exactly the case it is least likely
            // to have tested.
            //
            // `BadRequest` and not `BadInstruction`: that code classifies an
            // unknown *name* in a URL, and this is a body that would not
            // deserialize. See `ErrorCode`.
            .app_data(web::JsonConfig::default().error_handler(|err, _| {
                let body = ApiError::coded(ErrorCode::BadRequest, err.to_string());
                actix_web::error::InternalError::from_response(
                    err,
                    HttpResponse::BadRequest().json(body),
                )
                .into()
            }))
            .app_data(store.clone())
            .app_data(catalog.clone())
            .app_data(status.clone())
            .app_data(submit.clone())
            .app_data(log.clone())
            .app_data(group_state.clone())
            .app_data(config.clone())
            .app_data(inventory.clone())
            .app_data(stamp.clone())
            .app_data(fields.clone())
            .app_data(writes.clone())
            .app_data(docs.clone())
            .service(
                // A `resource` rather than `App::route`, which is otherwise the
                // same thing spelled shorter: `route` hoists the method guard onto
                // the resource, so a request with the wrong method fails to match
                // the *path* and is answered 404. Keeping the guard on the route
                // means the path matches and the method does not, which is what
                // 405 with an `Allow` header says — the answer that tells a
                // misconfigured probe what to change.
                web::resource("/health_check").route(web::get().to(health_check)),
            )
            // The reads routes. Three resources cover every queryable field
            // of every device, because `{field}` is a path parameter carried
            // through to the store rather than a symbol compiled in — see
            // `handlers::reads` for why this is not a generated route per
            // field.
            //
            // Registered longest-path-first. actix matches in registration
            // order, and `/fields/{field}` would otherwise be tried against
            // `/fields/FIRMWARE/history` first; it does not match (a path
            // parameter stops at the `/`), so the order is not load-bearing
            // today — but it is the order that stays correct if a segment ever
            // becomes a tail match.
            // Grouping the versioned API paths under a "/v1" scope
            .service(
                web::scope("/v1")
                    // Each scope's segment comes from `handlers::target` rather
                    // than a literal here, because that module builds the "try
                    // this URL instead" half of every cross-space 404 out of the
                    // same constant. Two literals could disagree, and the way
                    // they would disagree is a refusal pointing at a second 404.
                    .service(
                        web::scope(READS)
                            // TODO .wrap(YourAuthMiddleware::default())
                            //
                            // The scope root: which fields the routes below
                            // accept. An empty resource path matches the scope
                            // itself and nothing under it, so unlike every
                            // other registration here its position is free —
                            // it can neither swallow a longer path nor be
                            // swallowed by one. First, because it is where a
                            // reader with no field name yet has to start.
                            .service(web::resource("").route(web::get().to(field_catalog)))
                            .service(
                                web::resource("/devices/{id}/fields/{field}/history")
                                    .route(web::get().to(field_history)),
                            )
                            .service(
                                web::resource("/devices/{id}/fields/{field}")
                                    .route(web::get().to(read_field)),
                            )
                            .service(
                                web::resource("/devices/{id}/fields")
                                    .route(web::get().to(list_fields)),
                            )
                            // The fleet index, last of the device routes
                            // because it is the shortest — it is a bare
                            // `/devices` with everything above it one segment
                            // longer, so nothing can be tried against it first.
                            .service(web::resource("/devices").route(web::get().to(list_fleet)))
                            // The group routes, read and write, in the same
                            // longest-path-first order and ahead of the bare
                            // `/groups/{id}` for the same reason `/devices/{id}` comes
                            // after everything under it.
                            .service(
                                web::resource("/groups/{id}/fields/{field}/history")
                                    .route(web::get().to(group_field_history)),
                            )
                            .service(
                                web::resource("/groups/{id}/fields/{field}")
                                    .route(web::get().to(read_group_field)),
                            )
                            .service(
                                web::resource("/groups/{id}/fields")
                                    .route(web::get().to(list_group_fields)),
                            )
                            // The group index, last of the group routes for
                            // the reason the fleet index is last of the device
                            // ones: it is a bare `/groups` with everything
                            // above it one segment longer.
                            .service(
                                web::resource("/groups").route(web::get().to(list_fleet_groups)),
                            ),
                    )
                    .service(
                        web::scope(WRITES)
                            // The scope root, as under `reads` above: which
                            // names a write may address. Worth contrasting with
                            // the `/{id}` resource at the bottom of this scope,
                            // which is the registration whose order *is* load-
                            // bearing: `/{id}` matches one segment and this
                            // matches none, so a write id can never be read as
                            // this route and this route can never shadow a
                            // write id.
                            .service(web::resource("").route(web::get().to(writes_catalog)))
                            // The write routes. Same longest-path-first discipline, and
                            // here it earns its keep: `/recording/start` must be
                            // registered before `/recording`, or the shorter resource
                            // is tried first. It does not match (a literal segment is
                            // not a path parameter), so the order is still not
                            // load-bearing today — but the two now differ by a suffix
                            // rather than by a whole segment, which is one edit away
                            // from mattering.
                            .service(
                                web::resource("/devices/{id}/recording/start")
                                    .route(web::post().to(start_recording)),
                            )
                            .service(
                                web::resource("/devices/{id}/recording/stop")
                                    .route(web::post().to(stop_recording)),
                            )
                            .service(
                                web::resource("/devices/{id}/recording/pause")
                                    .route(web::post().to(pause_recording)),
                            )
                            .service(
                                web::resource("/devices/{id}/reboot").route(web::post().to(reboot)),
                            )
                            .service(
                                web::resource("/devices/{id}/recording")
                                    .route(web::get().to(read_desired_recording_state)),
                            )
                            .service(
                                web::resource("/devices/{id}/metadata/{field}")
                                    .route(web::put().to(set_metadata)),
                            )
                            .service(
                                web::resource("/devices/{id}/settings/{field}")
                                    .route(web::put().to(set_setting)),
                            )
                            .service(
                                web::resource("/devices/{id}/history")
                                    .route(web::get().to(list_writes)),
                            )
                            .service(
                                web::resource("/groups/{id}/recording/start")
                                    .route(web::post().to(start_group_recording)),
                            )
                            .service(
                                web::resource("/groups/{id}/recording/stop")
                                    .route(web::post().to(stop_group_recording)),
                            )
                            .service(
                                web::resource("/groups/{id}/recording/pause")
                                    .route(web::post().to(pause_group_recording)),
                            )
                            .service(
                                web::resource("/groups/{id}/reboot")
                                    .route(web::post().to(reboot_group)),
                            )
                            .service(
                                web::resource("/groups/{id}/recording")
                                    .route(web::get().to(read_group_desired_recording_state)),
                            )
                            .service(
                                web::resource("/groups/{id}/metadata/{field}")
                                    .route(web::put().to(set_group_metadata)),
                            )
                            .service(
                                web::resource("/groups/{id}/settings/{field}")
                                    .route(web::put().to(set_group_setting)),
                            )
                            .service(
                                web::resource("/groups/{id}/history")
                                    .route(web::get().to(list_group_writes)),
                            )
                            // Last in the scope, and this is the registration
                            // whose order carries weight. `/{id}` is a single
                            // path parameter on the scope root, so it would
                            // match `devices` or `groups` if it were tried
                            // first — every route above it would become
                            // `GET /v1/writes/{id}` with the id `devices`.
                            // A path parameter stops at the `/`, so a longer
                            // path cannot reach it, and one segment is exactly
                            // what a write id is.
                            .service(web::resource("/{id}").route(web::get().to(read_write))),
                    )
                    .service(
                        web::scope(INVENTORY)
                            // The inventory routes, registered after everything under
                            // `/devices/{id}/…` so the bare `{id}` resource cannot be
                            // tried against a longer path first. `/devices` last of the
                            // three, because it is the shortest.
                            // The document routes. Under `/config` rather than
                            // `/devices` because both take the whole thing —
                            // defaults, devices and groups — and neither is
                            // about the device list alone.
                            .service(
                                web::resource("/config/export").route(web::get().to(export_config)),
                            )
                            .service(
                                web::resource("/config/reset").route(web::post().to(reset_config)),
                            )
                            .service(
                                web::resource("/devices/{id}")
                                    .route(web::get().to(read_device))
                                    .route(web::put().to(replace_device))
                                    .route(web::delete().to(remove_device)),
                            )
                            .service(
                                web::resource("/devices")
                                    .route(web::get().to(list_devices))
                                    .route(web::post().to(add_device)),
                            )
                            .service(
                                web::resource("/groups/{id}")
                                    .route(web::get().to(read_group))
                                    .route(web::put().to(replace_group))
                                    .route(web::delete().to(remove_group)),
                            )
                            .service(
                                web::resource("/groups")
                                    .route(web::get().to(list_groups))
                                    .route(web::post().to(add_group)),
                            ),
                    )
                    .service(
                        web::scope(CONFIG)
                            // The one scope with no path parameter anywhere in
                            // it, which is why it is two resources rather than
                            // a dozen: there is one config, and every route
                            // here addresses the whole of it.
                            //
                            // `/reload` first out of the same
                            // longest-path-first habit as the scopes above,
                            // though here it settles nothing — an empty
                            // resource path matches the scope itself and
                            // nothing under it, so neither can shadow the
                            // other whichever order they are registered in.
                            .service(web::resource("/reload").route(web::post().to(reload_config)))
                            .service(
                                // Two methods on one resource, which is what
                                // makes the wrong verb a 405 with an `Allow`
                                // header rather than a 404 — the answer that
                                // tells a caller reaching for `PUT` what to
                                // send instead.
                                web::resource("")
                                    .route(web::get().to(read_config))
                                    .route(web::patch().to(patch_config)),
                            ),
                    ),
            )
            // The docs, registered last and unversioned. Outside the scope
            // because a document that described only `/v1` from a `/v1` path
            // could not describe the route that lists the versions.
            //
            // Three exact paths, no tail match: the page loads exactly one
            // asset and it is named here, so there is no `{_:.*}` resource that
            // has to be kept out of the way of everything registered above.
            // Ordering is therefore not load-bearing for these three the way it
            // is for the reads routes — the note there stands on its own.
            .service(web::resource(OPENAPI_JSON_PATH).route(web::get().to(openapi_json)))
            .service(web::resource(SCALAR_UI_PATH).route(web::get().to(scalar_ui)))
            .service(web::resource(SCALAR_JS_PATH).route(web::get().to(scalar_js)))
            // `/scalar/` with a trailing slash, sent to `/scalar`.
            //
            // The resource above is the exact path `/scalar`, so the slashed
            // form matches nothing and falls through to a bare 404. That is a
            // URL a person types — this is the one route in the application
            // reached by someone typing rather than by a program following a
            // contract — so the trailing slash cannot be a thing they are
            // expected to get right.
            //
            // A redirect rather than `NormalizePath` middleware: that would fold
            // the slash on *every* path, quietly making `/health_check/` a
            // working alias for `/health_check` and turning the deliberate 404s
            // and 405s above into a set of near-misses that all resolve. The
            // problem is one path's, and so is the fix.
            .service(web::redirect("/api/", SCALAR_UI_PATH))
            // The frontend, under `/ui`. Registered through `configure` rather
            // than inline because with the `ui` feature off it registers
            // nothing at all, and a `#[cfg]` in the middle of this chain would
            // make the shape of the application depend on a feature.
            //
            // Its position is free, unlike the reads routes': everything it
            // registers is either an exact `/` or inside a `web::scope`, so it
            // can neither shadow a route above nor be shadowed by one. Last
            // anyway, because that is where a reader expects the catch-all to
            // be. See `crate::ui` for why the frontend owns a subtree rather
            // than the root.
            .configure(|cfg| ui.apply(cfg))
    })
    .listen(listeners.tcp)?;
    #[cfg(unix)]
    let server = match listeners.unix {
        Some(socket) => server.listen_uds(socket)?,
        None => server,
    };
    let server = server
        // The composition root owns the process's shutdown signal (it has a sync
        // driver to stop as well, in an order this crate knows nothing about).
        // Left enabled, actix installs its own SIGINT/SIGTERM handlers and two
        // owners race for one ctrl-c.
        .disable_signals()
        .run();

    Ok(server)
}
