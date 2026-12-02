//! tests/openapi.rs — the API description, and whether it describes *this* API.
//!
//! Black-box like the scope suites: the real server on a real socket, and
//! the document read back over HTTP rather than built in-process. What is worth
//! pinning is what a browser pointed at a running server receives.
//!
//! # The one thing that can drift, and the test that stops it
//!
//! Almost everything in the document is derived — schemas come off the DTOs'
//! `ToSchema`, query parameters off `ReadQuery`'s `IntoParams` — so almost
//! nothing here *can* disagree with the server. The exception is the path
//! strings: `#[utoipa::path(path = "...")]` on a handler and
//! `web::resource("...")` in `startup` are two literals, written twice, that
//! nothing pairs. Move a route in one and not the other and the document
//! confidently advertises a URL that answers 404.
//!
//! So [`every_documented_operation_is_one_the_server_serves`] closes the loop from
//! the outside: it reads the paths the *server* published, fills their
//! parameters with data the store has been seeded with, and requests each one.
//! A documented-but-unrouted path is the only way that test fails, which is
//! precisely the drift the literals allow.
//!
//! That direction alone leaves a hole, and it is the one that actually bit: a
//! handler routed in `startup` *and* carrying a `#[utoipa::path]` attribute is
//! still absent from the document unless it is also named in `Docs`'s
//! `paths(..)` list — a third literal nothing pairs with the other two. Seven
//! inventory routes shipped that way, serving correctly and invisible at `/api`.
//! [`every_attributed_handler_is_registered_in_the_document`] closes it by
//! counting the attributes in the source against the operations in the document.
//!
//! What is left open is narrower: a route added to `startup` with no attribute
//! at all. Nothing here starts from the route table, so that is still missing
//! rather than wrong — but it is also a route nobody wrote documentation for,
//! which is a more visible omission than one that was written and dropped.
//!
//! # The failure that does not surface, and why it gets its own test
//!
//! Every drift above is visible from outside: an operation missing from the
//! document is missing from `/api`, a path that moved answers 404. A `$ref` to
//! a schema the document never defines is not. The document still serves,
//! Scalar still renders it, and the hole surfaces only in whatever reads the
//! document as a *contract* — `openapi-typescript` resolves and bundles before
//! it emits, so one bad ref anywhere aborts the entire client codegen, with a
//! JSON pointer for a message and nothing pointing back at the derive.
//!
//! The cause is structural rather than careless. `components(schemas(..))` in
//! `Docs` names only top-level bodies and utoipa walks into them for the rest,
//! which is why that list stays short and does not rot as types are added. But
//! the walk starts from bodies, and a type reachable *only* through `params(..)`
//! sits under none of them: `ExportQuery` derives `IntoParams`, which writes a
//! `$ref` to its `format` field's enum and registers nothing, so `ExportFormat`
//! was referenced by the export route and defined nowhere.
//!
//! [`the_document_has_no_dangling_refs`] closes it by walking every ref in the
//! whole document rather than the schema subtree — parameters included, because
//! that is where this class of hole lives — and reporting the pointer it was
//! found at, in the shape the generator reports. The query-string structs are
//! the standing risk: each one is a place a non-primitive field can be
//! referenced into the document without being registered in it.
//!
//! # The other place a path is written by hand: the prose
//!
//! A route attribute is not the only literal naming a URL. utoipa lifts each
//! handler's doc comment into the operation — first paragraph to `summary`, the
//! rest to `description` — and the response and tag descriptions are prose too,
//! so a path named in any of them is rendered beside the real one in Scalar with
//! nothing pairing the two.
//!
//! That is exactly where this drifted. Each handler opens with the route it
//! serves, and the handlers are written *inside* a scope module, so the natural
//! thing to write is the path as the attribute spells it — `GET
//! /devices/{id}/history`. But the attribute's `path` is only half a URL; the
//! `context_path` above it carries the rest. Scalar renders the whole one, so
//! the summary said `/devices/{id}/history` while the request example beside it
//! said `/v1/writes/devices/{id}/history`, and a reader had two paths and no
//! way to tell which was the API.
//!
//! Two tests hold the prose to the document it is rendered in:
//! [`every_operation_summary_opens_with_the_route_it_documents`] requires each
//! summary to open with the operation's own method and full path, so the
//! scope-relative form cannot survive; and
//! [`every_path_in_the_prose_is_one_this_document_declares`] checks every other
//! URL mentioned anywhere in the document — cross-references between routes,
//! mostly, which are the ones that rot silently when a scope moves.

#![expect(
    clippy::disallowed_types,
    reason = "the tests seed the store through `WriteStore`, standing in for sismatic-sync; the crate itself may not name it (see its clippy.toml)"
)]

use std::net::TcpListener;
use std::sync::Arc;

use sismatic_api_types::{Intent, Read, ReadValue, RecordingState, Timestamp};
use sismatic_store::outbox::{Submission, WriteSubmit};
use sismatic_store::{DynReadStore, WriteStore};
use sismatic_store_memory::MemoryStore;

mod harness;

/// The device and field every seeded read uses, and the values substituted
/// into `{id}` and `{field}` when a documented path is requested. The device is
/// the harness catalog's, so the write routes recognise it — an id the catalog
/// does not hold now answers 404, which this suite reads as a missing route.
const DEVICE: &str = harness::DEVICE;
const FIELD: &str = "RUNNING_STATE";
/// The write id `{id}` becomes on the `/v1/writes` scope root. The first id the
/// harness's counting stamp issues, which is the one the seeded submission
/// below receives.
const WRITE: &str = "cmd-1";

/// Start the application over a store holding one read of [`FIELD`] on
/// [`DEVICE`], and an outbox holding one write; return its base URL.
///
/// Seeded rather than empty so that a handler *reached* can never answer 404 of
/// its own accord — which is what lets the drift test read a 404 as "no such
/// route" and nothing else.
async fn spawn_app() -> String {
    let store = MemoryStore::default();
    store
        .upsert_latest(Read {
            device: DEVICE.into(),
            field: FIELD.into(),
            value: ReadValue::State(RecordingState::Started),
            at: Timestamp("2026-07-23T14:03:11Z".into()),
        })
        .await
        .expect("seeding the store");
    let store: DynReadStore = Arc::new(store);

    let listener = TcpListener::bind("127.0.0.1:0").expect("binding an ephemeral port");
    let port = listener
        .local_addr()
        .expect("reading the bound address")
        .port();

    let outbox = harness::serve(listener, store);
    // Submitted straight through the port rather than over HTTP: this suite is
    // about the document, and a seeding step that went through a route would
    // make it depend on the very routing it is checking.
    outbox
        .submit(Submission {
            ids: vec![WRITE.to_owned()],
            targets: vec![DEVICE.to_owned()],
            // Filed against the group as well, so `/v1/reads/groups/{id}/fields`
            // has an expectation to return and cannot 404 or 500 of its own
            // accord — the same reason the store below is seeded.
            group: Some(harness::GROUP.to_owned()),
            batch: None,
            barrier: None,
            intent: Intent::SetSetting {
                field: "TIMEZONE".to_owned(),
                value: "UTC".to_owned(),
            },
            at: Timestamp(harness::AT.to_owned()),
            idempotency_key: None,
        })
        .await
        .expect("seeding the outbox");

    format!("http://127.0.0.1:{port}")
}

/// Fetch and parse the served OpenAPI document.
async fn document(address: &str) -> serde_json::Value {
    let response = reqwest::get(format!("{address}/api-docs/openapi.json"))
        .await
        .expect("requesting the openapi document");
    assert_eq!(response.status().as_u16(), 200);
    response.json().await.expect("parsing the document as JSON")
}

#[tokio::test]
async fn the_document_is_served_as_openapi_json() {
    let address = spawn_app().await;

    let doc = document(&address).await;

    // The version field is what tells a generator which dialect it is reading,
    // so it is the one key whose absence makes the rest unusable.
    assert!(
        doc["openapi"].as_str().is_some_and(|v| v.starts_with("3.")),
        "expected an OpenAPI 3.x document, got {}",
        doc["openapi"]
    );
    assert_eq!(doc["info"]["title"], "Sismatic API");
    // Read from the crate's metadata rather than written out, so a release bump
    // cannot leave a stale number in the document.
    assert_eq!(doc["info"]["version"], env!("CARGO_PKG_VERSION"));
}

#[tokio::test]
async fn every_documented_operation_is_one_the_server_serves() {
    let address = spawn_app().await;
    let doc = document(&address).await;

    let paths = doc["paths"].as_object().expect("paths is an object");
    // A document that described nothing would pass the loop below vacuously.
    assert_eq!(
        paths.len(),
        36,
        "expected every documented route, got {:?}",
        paths.keys().collect::<Vec<_>>()
    );

    let client = reqwest::Client::new();
    let mut checked = 0;

    for (template, item) in paths {
        let operations = item.as_object().expect("a path item is an object");
        for (method, _) in operations {
            let url = format!("{address}{}", fill(template));
            let request = match method.as_str() {
                "get" => client.get(&url),
                "post" => client.post(&url),
                // The two write bodies the document declares. A `PUT` with no
                // body is a 400 from the extractor, which would be
                // indistinguishable from a route that does not exist.
                "put" => client.put(&url).json(&serde_json::json!({"value": "x"})),
                // The config scope's body, and the one that says the most about
                // this suite's purpose: `{}` is a patch that names nothing, so
                // the route is reached and applies nothing. A `PATCH` with no
                // body at all would be a 400 from the extractor, which reads
                // exactly like a route that does not exist.
                "patch" => client.patch(&url).json(&serde_json::json!({})),
                // The inventory scope's removals. No body, and the stated
                // inventory double knows the fixture device and group — so a
                // `404` here is a routing failure and nothing else, which is
                // the whole point of the assertion below.
                "delete" => client.delete(&url),
                other => panic!("{template} documents an unhandled method: {other}"),
            };
            let status = request
                .send()
                .await
                .unwrap_or_else(|e| panic!("requesting {method} {url}: {e}"))
                .status()
                .as_u16();

            // Not "is it 200": several of these routes answer `202`, and a
            // `pause` against an idle device answers a perfectly correct `409`.
            // What drift produces is a *routing* failure — 404 for a path the
            // server does not have, 405 for a method it does not accept on that
            // path — and those are what this rules out. The store and the
            // outbox are seeded so that no handler reached at all can 404 of
            // its own accord. What each route answers on its own terms is
            // `tests/writes/`.
            assert!(
                status != 404 && status != 405,
                "the document advertises {method} {template}, but {method} {url} \
                 answered {status}; the `#[utoipa::path]` attribute and the route \
                 in `startup` disagree"
            );
            checked += 1;
        }
    }

    // More operations than paths, because several resources carry a verb each:
    // `/v1/config` is read and written, and the inventory scope's two device and
    // two group resources each carry a read plus the mutations. Asserted rather
    // than assumed, because a path that gained a second method and lost it in
    // `startup` would otherwise slip through as "36 paths, still fine".
    assert_eq!(checked, 43, "expected every documented operation");
}

/// Every handler carrying a `#[utoipa::path]` attribute appears in the document.
///
/// The other direction, and the one the module docs above used to concede was
/// open. [`every_documented_operation_is_one_the_server_serves`] starts from the
/// document and checks the server answers; a handler *routed and attributed* but
/// left out of `Docs`'s `paths(..)` list is invisible to it — the operation
/// simply is not there to be checked, and `/api` shows an API missing routes the
/// server serves.
///
/// That is not hypothetical: seven inventory routes shipped that way. utoipa
/// requires each handler to be named in `paths(..)`, so the attribute on the
/// handler and the entry in that list are a third pair of literals nothing pairs
/// — the same failure mode as `path` versus `web::resource`, one level up.
///
/// Counted from the source rather than derived, because there is nothing to
/// derive from: the attribute expands to a type whose only registration is the
/// list itself. A count is enough — an attributed handler that is not registered
/// makes the two disagree, whichever one it is.
#[tokio::test]
async fn every_attributed_handler_is_registered_in_the_document() {
    let address = spawn_app().await;
    let doc = document(&address).await;

    let documented: usize = doc["paths"]
        .as_object()
        .expect("paths is an object")
        .values()
        .map(|item| item.as_object().expect("a path item is an object").len())
        .sum();

    let handlers = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/handlers");
    let mut attributed = 0;
    let mut files: Vec<_> = std::fs::read_dir(&handlers)
        .expect("reading the handlers directory")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "rs"))
        .collect();
    files.sort();
    assert!(
        !files.is_empty(),
        "no handler sources at {}",
        handlers.display()
    );

    for file in &files {
        let source = std::fs::read_to_string(file).expect("reading a handler source");
        attributed += source.matches("#[utoipa::path(").count();
    }

    assert_eq!(
        attributed, documented,
        "{attributed} handlers carry a `#[utoipa::path]` attribute but the document \
         describes {documented} operations; a handler is attributed and routed but \
         missing from `Docs`'s `paths(..)` list, so `/api` does not show it"
    );
}

/// Substitute a documented path template's parameters with data the fixtures
/// hold.
///
/// `{id}` means three different things depending on where it sits: a group id
/// in the `/groups/` half of any scope, a device id in the `/devices/` half, and
/// a write id on the one route that sits on a scope root rather than in either
/// half. They share a spelling and nothing else, and filling one route with
/// another's id produces a handler's own honest 404 that looks exactly like a
/// missing route.
///
/// The write route is matched whole rather than by prefix: every write route
/// is *also* under `/v1/writes/`, and a prefix test would hand them all a
/// write id.
fn fill(template: &str) -> String {
    let id = if template == "/v1/writes/{id}" {
        WRITE
    } else if template.contains("/groups/") {
        harness::GROUP
    } else {
        DEVICE
    };
    template.replace("{id}", id).replace("{field}", FIELD)
}

#[tokio::test]
async fn every_operation_summary_opens_with_the_route_it_documents() {
    // The convention every handler follows — open the doc comment with the route
    // — turned into an invariant, because the convention on its own is what
    // drifted: written next to `path = "/devices/{id}/history"`, the obvious
    // thing to write is that same string, and it is not the URL. Requiring the
    // *document's* own path here means the only spelling that passes is the one
    // a reader can paste into a client.
    //
    // Only the opening span is pinned, and only as far as the path: what follows
    // it is free prose, and a query string inside it is the history routes
    // spelling out their filters. What is held is that a summary exists at all
    // and that the route it opens with is this operation's own.
    let address = spawn_app().await;
    let doc = document(&address).await;

    for (template, item) in doc["paths"].as_object().expect("paths is an object") {
        for (method, operation) in item.as_object().expect("a path item is an object") {
            let summary = operation["summary"].as_str().unwrap_or_else(|| {
                panic!(
                    "{method} {template} carries no summary; Scalar renders the \
                     operation with no title at all"
                )
            });
            // The source wraps a long summary across `///` lines, which reaches
            // the document as a newline that may fall inside the backticks.
            // Whitespace is not the subject here, so it is flattened first.
            let summary = summary.split_whitespace().collect::<Vec<_>>().join(" ");
            let opening = summary
                .strip_prefix('`')
                .and_then(|rest| rest.split('`').next())
                .map(|span| span.split('?').next().unwrap_or(span).to_owned());
            let expected = format!("{} {template}", method.to_uppercase());
            assert_eq!(
                opening.as_deref(),
                Some(expected.as_str()),
                "{method} {template} opens its summary with {summary:?}, which does \
                 not name the route it documents"
            );
        }
    }
}

/// Every URL named in the document's prose, as `(where it was written, the URL)`.
///
/// Only inside backticks: that is how this codebase writes a path, and it keeps
/// the scan off prose that merely contains a slash. Anything `/`-initial within
/// a code span is a claim about this API's URL space, and the caller checks it.
fn quoted_paths(doc: &serde_json::Value) -> Vec<(String, String)> {
    fn scan(found: &mut Vec<(String, String)>, where_: &str, prose: &serde_json::Value) {
        let Some(prose) = prose.as_str() else { return };
        // Odd indices are the spans between backticks; an unterminated final
        // span cannot exist, since `split` yields the tail at an even index.
        for span in prose.split('`').skip(1).step_by(2) {
            for token in span.split_whitespace() {
                let token = token.trim_end_matches(['.', ',', ';', ':']);
                // A query string is not part of the path, and the history routes
                // document theirs in the summary.
                let token = token.split('?').next().unwrap_or(token);
                if token.starts_with('/') && token.len() > 1 {
                    found.push((where_.to_owned(), token.to_owned()));
                }
            }
        }
    }

    let mut found = Vec::new();
    scan(&mut found, "info", &doc["info"]["description"]);
    for tag in doc["tags"].as_array().expect("the document declares tags") {
        let where_ = format!("the '{}' tag", tag["name"].as_str().expect("a tag name"));
        scan(&mut found, &where_, &tag["description"]);
    }
    for (template, item) in doc["paths"].as_object().expect("paths is an object") {
        for (method, operation) in item.as_object().expect("a path item is an object") {
            let where_ = format!("{method} {template}");
            scan(&mut found, &where_, &operation["summary"]);
            scan(&mut found, &where_, &operation["description"]);
            for parameter in operation["parameters"].as_array().unwrap_or(&Vec::new()) {
                scan(&mut found, &where_, &parameter["description"]);
            }
            let responses = operation["responses"].as_object();
            for (status, response) in responses.into_iter().flatten() {
                scan(
                    &mut found,
                    &format!("{where_} [{status}]"),
                    &response["description"],
                );
            }
        }
    }
    found
}

/// Whether `quoted` could be a real URL of a server serving `declared`.
///
/// True when it is a segment-wise prefix of some declared path, comparing a
/// `{parameter}` on either side as a wildcard. Three shapes have to pass, and
/// they are all things the prose legitimately writes:
///
/// * the path itself — `/v1/writes/groups/{id}/history`;
/// * a *prefix* of one, which is how a whole half of a scope is named in a
///   sentence — `/v1/writes/groups`, meaning "the group routes";
/// * a template with a parameter filled in, which is how a concrete example is
///   given — `/v1/reads/devices/{id}/fields/RUNNING_STATE`.
///
/// What it rejects is the drift: `/devices/{id}/history` is a prefix of nothing
/// this server serves, because every path starts with a scope.
fn is_documented(quoted: &str, declared: &[&String]) -> bool {
    fn segments(path: &str) -> Vec<&str> {
        path.trim_matches('/').split('/').collect()
    }

    let quoted = segments(quoted);
    declared.iter().any(|path| {
        let path = segments(path);
        quoted.len() <= path.len()
            && quoted
                .iter()
                .zip(&path)
                .all(|(q, p)| q == p || q.starts_with('{') || p.starts_with('{'))
    })
}

#[tokio::test]
async fn every_path_in_the_prose_is_one_this_document_declares() {
    // The summaries are held down route by route above. This is the rest of the
    // prose, where a path is named to point at a *different* route than the one
    // being described — "this id names a device group; `/v1/writes/groups/{id}/history`
    // is the answer". Those are the most useful sentences in the document and
    // the ones nothing else checks: the route they name is not the route they
    // are attached to, so moving a scope leaves them pointing at a 404 while
    // every other test still passes.
    let address = spawn_app().await;
    let doc = document(&address).await;

    let declared: Vec<&String> = doc["paths"]
        .as_object()
        .expect("paths is an object")
        .keys()
        .collect();

    let quoted = quoted_paths(&doc);
    // A scan that found nothing would pass while saying nothing, and the
    // cross-references it exists for are the reason it is worth running.
    assert!(
        quoted.len() > 20,
        "expected the prose to reference paths, found {quoted:?}"
    );

    for (where_, path) in &quoted {
        assert!(
            is_documented(path, &declared),
            "{where_} names `{path}`, which is not a path this server serves — \
             a scope-relative path from a `#[utoipa::path]` attribute, or a \
             cross-reference left behind when a route moved"
        );
    }
}

#[tokio::test]
async fn the_versioned_routes_are_documented_under_their_scope() {
    // The `/v1` prefix comes from `web::scope` in `startup` and from
    // `context_path` in each path attribute — a third literal, and the one a
    // reader of the document depends on to build a working URL.
    let address = spawn_app().await;
    let doc = document(&address).await;

    let paths = doc["paths"].as_object().expect("paths is an object");
    let versioned: Vec<&String> = paths.keys().filter(|p| p.starts_with("/v1/")).collect();

    assert_eq!(
        versioned.len(),
        35,
        "expected every reads, group, writes and inventory route under /v1, \
         got {:?}",
        paths.keys().collect::<Vec<_>>()
    );
    // ...and the health check deliberately outside it: a liveness probe is not
    // part of the versioned contract.
    assert!(paths.contains_key("/health_check"));
}

/// Tags name the *question* a route answers, not the resource in its path.
///
/// `inventory` covers `/v1/devices` and `/v1/groups` alike; `writes` accepts
/// either kind of id, since the two share one namespace on the write side; and
/// `reads` covers the device field routes and the group field routes both.
/// The axis is worth pinning because the other one is the tempting mistake: a
/// tag named after a resource would file `/v1/groups/{id}` and
/// `/v1/reads/groups/{id}/fields` in different sections of one document while leaving
/// `/v1/groups` beside `/v1/devices`, and would hand a generated client a
/// `GroupsApi` that does not contain `listGroups`.
#[tokio::test]
async fn tags_name_the_question_a_route_answers_not_the_resource_it_names() {
    let address = spawn_app().await;
    let doc = document(&address).await;

    let declared: Vec<&str> = doc["tags"]
        .as_array()
        .expect("the document declares tags")
        .iter()
        .map(|t| t["name"].as_str().expect("a tag name"))
        .collect();
    assert_eq!(
        declared,
        ["reads", "inventory", "writes", "config", "health"]
    );

    // Every operation carries exactly one tag, and it is one of those five. An
    // untagged operation lands in the renderer's catch-all bucket, which is how
    // a route goes missing from the rendered document without going missing from
    // the server.
    for (template, item) in doc["paths"].as_object().expect("paths is an object") {
        for (method, operation) in item.as_object().expect("a path item is an object") {
            let tags: Vec<&str> = operation["tags"]
                .as_array()
                .unwrap_or_else(|| panic!("{method} {template} carries no tags"))
                .iter()
                .map(|t| t.as_str().expect("a tag"))
                .collect();
            assert_eq!(tags.len(), 1, "{method} {template} carries {tags:?}");
            assert!(
                declared.contains(&tags[0]),
                "{method} {template} is tagged '{}', which the document does not declare",
                tags[0]
            );
        }
    }

    // The pairing the axis exists for: one device route and one group route,
    // asking the same question, filed together.
    for path in [
        "/v1/reads/devices/{id}/fields/{field}",
        "/v1/reads/groups/{id}/fields/{field}",
    ] {
        assert_eq!(doc["paths"][path]["get"]["tags"][0], "reads", "for {path}");
    }
    // ...and the counterpart: two paths sharing the `/v1/groups` prefix that
    // answer different questions, filed apart.
    assert_eq!(
        doc["paths"]["/v1/inventory/groups/{id}"]["get"]["tags"][0],
        "inventory"
    );
}

#[tokio::test]
async fn the_history_route_documents_the_query_filters() {
    // These come from `ReadQuery`'s `IntoParams` rather than from a list
    // restated in the route attribute, so this test is really about that
    // derivation still reaching the document.
    let address = spawn_app().await;
    let doc = document(&address).await;

    let params = doc["paths"]["/v1/reads/devices/{id}/fields/{field}/history"]["get"]["parameters"]
        .as_array()
        .expect("the history route documents parameters");

    let query: Vec<&str> = params
        .iter()
        .filter(|p| p["in"] == "query")
        .map(|p| p["name"].as_str().expect("a parameter name"))
        .collect();

    assert_eq!(query, ["field", "start", "end", "where", "filter", "limit"]);
}

#[tokio::test]
async fn the_single_subject_routes_document_filter_and_the_where_they_refuse() {
    // From `FilterQuery`'s `IntoParams`. `where` is documented because it is
    // read, to be refused with a pointer to the index, rather than ignored.
    let address = spawn_app().await;
    let doc = document(&address).await;

    for path in [
        "/v1/reads/devices/{id}/fields",
        "/v1/reads/devices/{id}/fields/{field}",
        "/v1/reads/groups/{id}/fields",
        "/v1/reads/groups/{id}/fields/{field}",
    ] {
        let params = doc["paths"][path]["get"]["parameters"]
            .as_array()
            .unwrap_or_else(|| panic!("{path} documents parameters"));
        let query: Vec<&str> = params
            .iter()
            .filter(|p| p["in"] == "query")
            .map(|p| p["name"].as_str().expect("a parameter name"))
            .collect();
        assert_eq!(query, ["filter", "where"], "{path}");
    }
}

#[tokio::test]
async fn the_fleet_route_documents_its_filters_under_their_wire_names() {
    // Same derivation as the history route's four, plus the one parameter in
    // the API whose field name and wire name differ: `where` is a Rust keyword,
    // so `FleetQuery` spells the field `predicates` and renames it. The document
    // has to show the name a caller sends — a client generated against
    // `predicates` would put its filter in a parameter the server never reads,
    // and would silently receive the whole unfiltered fleet.
    let address = spawn_app().await;
    let doc = document(&address).await;

    let params = doc["paths"]["/v1/reads/devices"]["get"]["parameters"]
        .as_array()
        .expect("the fleet route documents parameters");

    let query: Vec<&str> = params
        .iter()
        .filter(|p| p["in"] == "query")
        .map(|p| p["name"].as_str().expect("a parameter name"))
        .collect();

    assert_eq!(
        query,
        [
            "fields", "devices", "group", "where", "filter", "limit", "after"
        ]
    );
}

#[tokio::test]
async fn the_group_index_documents_the_filters_that_are_its_own() {
    // The two indexes are not the same six parameters, and the document has to
    // show the difference: there is no `group` here, because groups do not
    // nest, and there is a `sync` here, because a device has nothing it was
    // collectively told to be. A client generated against the device index's
    // list would offer a filter this route ignores and hide the one it exists
    // for.
    let address = spawn_app().await;
    let doc = document(&address).await;

    let params = doc["paths"]["/v1/reads/groups"]["get"]["parameters"]
        .as_array()
        .expect("the group index documents parameters");

    let query: Vec<&str> = params
        .iter()
        .filter(|p| p["in"] == "query")
        .map(|p| p["name"].as_str().expect("a parameter name"))
        .collect();

    // `where` under its wire name here too — same `serde` rename, same reason.
    assert_eq!(
        query,
        [
            "fields", "groups", "where", "filter", "sync", "limit", "after"
        ]
    );
}

#[tokio::test]
async fn the_error_envelope_is_documented_where_it_can_be_returned() {
    // The failure shape is half the contract: a client branches on `code`, and
    // it can only do that if the document says which responses carry one.
    let address = spawn_app().await;
    let doc = document(&address).await;

    let not_found =
        &doc["paths"]["/v1/reads/devices/{id}/fields/{field}"]["get"]["responses"]["404"];
    assert!(
        !not_found.is_null(),
        "the latest-value route should document its 404"
    );

    let schema = &doc["components"]["schemas"]["ApiError"];
    assert!(
        schema["properties"]["code"].is_object(),
        "ApiError should carry the machine-readable code, got {schema}"
    );
    // The second machine-readable field, and the `Rejection` schema it refs.
    // A generated client gets a real union to switch on rather than four
    // values buried in `ErrorCode` with nothing saying which pair with a 409.
    assert!(
        schema["properties"]["rejection"].is_object(),
        "ApiError should carry the rejection, got {schema}"
    );
    let rejection = &doc["components"]["schemas"]["Rejection"];
    assert_eq!(
        rejection["enum"],
        serde_json::json!([
            "metadata_frozen",
            "already_recording",
            "already_paused",
            "not_recording",
            // A reboot asked of a device mid-take.
            "recording_in_progress",
            // The one that is not about recording state: a field the devices
            // file switches off for the target. It is in the same enum because
            // it shares the status and the axis — which precondition refused —
            // and apart from the other five in that waiting will never clear it.
            "field_disabled"
        ]),
        "got {rejection}"
    );
}

#[tokio::test]
async fn the_string_aliases_are_documented_as_strings() {
    // `DeviceId` and `FieldName` are `String` aliases, but a derive sees only
    // the name it was written with: left alone, utoipa refs a component it
    // invented called `String`, and every generated client grows a wrapper type
    // around a plain string. The `schema(value_type = String)` annotations in
    // `api-types` are what prevent that, and this is what notices if one is
    // dropped or a new alias field arrives without one.
    let address = spawn_app().await;
    let doc = document(&address).await;

    let schemas = doc["components"]["schemas"]
        .as_object()
        .expect("components.schemas is an object");
    assert!(
        !schemas.contains_key("String"),
        "a primitive leaked into components as a named schema: {:?}",
        schemas.keys().collect::<Vec<_>>()
    );

    let device = &doc["components"]["schemas"]["Read"]["properties"]["device"];
    assert_eq!(device["type"], "string", "got {device}");
}

#[tokio::test]
async fn the_document_has_no_dangling_refs() {
    // The hole the `components(schemas(..))` list leaves, caught from the one
    // angle that does not require knowing which types belong on it.
    //
    // Everything else about the document degrades visibly: a missing operation
    // is missing from `/api`, a wrong path answers 404. An unresolvable `$ref`
    // does not. The server serves the document, Scalar renders it — the ref
    // just shows as an empty schema in a page nobody reads that closely — and
    // the breakage lands instead on whatever consumes the document as a
    // contract. `openapi-typescript` resolves and bundles before it emits, so
    // one dangling ref anywhere aborts the client codegen entirely, with an
    // error naming a JSON pointer rather than anything a reader maps back to a
    // derive. That is a long way to carry a mistake made in a macro list.
    //
    // This walks every `$ref` in the whole document rather than the schema
    // subtree, because the one that shipped was not in a schema at all: it came
    // off `ExportQuery`'s `IntoParams`, which writes a ref to the `format`
    // field's enum and registers nothing. Anything reached only through
    // `params(..)` is invisible to the collector's walk over the registered
    // bodies, so parameters are precisely where this recurs.
    let address = spawn_app().await;
    let doc = document(&address).await;

    let defined: std::collections::BTreeSet<&str> = doc["components"]["schemas"]
        .as_object()
        .expect("components.schemas is an object")
        .keys()
        .map(String::as_str)
        .collect();

    let mut dangling = Vec::new();
    collect_dangling_refs(&doc, &mut String::new(), &defined, &mut dangling);

    assert!(
        dangling.is_empty(),
        "the document references schemas it does not define — a type reachable \
         only through `params(..)` has to be named in `components(schemas(..))` \
         explicitly: {dangling:#?}"
    );
}

/// Every `$ref` in `node` pointing at a `components/schemas` entry that
/// `defined` does not hold, each paired with the JSON pointer it was found at.
///
/// The pointer is the whole value of the assertion: `openapi-typescript`
/// reports a failure as `#/paths/~1v1~1inventory~1config~1export/get/...`, and
/// a test that said only *which* schema was missing would leave the reader to
/// find where it was asked for. Built in the same shape so the two read alike.
///
/// Refs are resolved against `#/components/schemas/` only. The document has no
/// others — no external files, no `#/components/parameters` — and a ref to
/// something this does not understand is better left to the assertion above
/// than silently treated as fine.
fn collect_dangling_refs(
    node: &serde_json::Value,
    pointer: &mut String,
    defined: &std::collections::BTreeSet<&str>,
    out: &mut Vec<String>,
) {
    const PREFIX: &str = "#/components/schemas/";

    match node {
        serde_json::Value::Object(fields) => {
            for (key, value) in fields {
                if key == "$ref" {
                    let target = value.as_str().unwrap_or_default();
                    if let Some(name) = target.strip_prefix(PREFIX)
                        && !defined.contains(name)
                    {
                        out.push(format!("{target} referenced at {pointer}"));
                    }
                    continue;
                }
                let restore = pointer.len();
                pointer.push('/');
                pointer.push_str(key);
                collect_dangling_refs(value, pointer, defined, out);
                pointer.truncate(restore);
            }
        }
        serde_json::Value::Array(items) => {
            for (index, value) in items.iter().enumerate() {
                let restore = pointer.len();
                pointer.push('/');
                pointer.push_str(&index.to_string());
                collect_dangling_refs(value, pointer, defined, out);
                pointer.truncate(restore);
            }
        }
        _ => {}
    }
}

#[tokio::test]
async fn the_export_format_is_documented_as_the_three_the_loader_takes() {
    // The specific ref that dangled, pinned from the front: the `format` query
    // parameter is the one place the document tells a client which spellings
    // the export route accepts, and it says so by reference. A generated client
    // gets a three-arm union from this and nothing from a bare string.
    let address = spawn_app().await;
    let doc = document(&address).await;

    let format = &doc["paths"]["/v1/inventory/config/export"]["get"]["parameters"][0];
    assert_eq!(format["name"], "format", "got {format}");

    let schema = &doc["components"]["schemas"]["ExportFormat"];
    assert_eq!(
        schema["enum"],
        // Lowercase, because that is what the devices-file loader dispatches
        // on and what `serde(rename_all)` puts on the wire — the variants are
        // `Toml`, `Yaml`, `Json` in Rust and would arrive capitalized without
        // it, which no `?format=` a reader would write.
        serde_json::json!(["toml", "yaml", "json"]),
        "got {schema}"
    );
}

#[tokio::test]
async fn the_ui_is_reachable_with_a_trailing_slash() {
    // The UI is the exact resource `/scalar`, so the slashed form matches no
    // resource at all. This is the one route in the application that a person
    // reaches by typing it, so it redirects rather than 404s.
    let address = spawn_app().await;

    let response = reqwest::get(format!("{address}/api/"))
        .await
        .expect("requesting the ui with a trailing slash");

    // The client followed the redirect, which is what a browser does.
    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(
        response.url().path(),
        "/api",
        "expected to land on the slashless path, got {}",
        response.url()
    );
}

#[tokio::test]
async fn the_slash_is_folded_for_the_ui_only() {
    // The counterpart of the test above, and the reason it is a redirect on one
    // route rather than `NormalizePath` across the application: the 404s and
    // 405s the other routes answer with are deliberate, and middleware that
    // folded trailing slashes everywhere would quietly turn them into aliases.
    let address = spawn_app().await;

    for path in ["/health_check/", "/v1/reads/devices/atrium-101/fields/"] {
        let status = reqwest::get(format!("{address}{path}"))
            .await
            .expect("requesting a slashed path")
            .status()
            .as_u16();

        assert_eq!(status, 404, "{path} should not have been normalized");
    }
}

#[tokio::test]
async fn the_ui_is_served_and_points_at_the_document() {
    let address = spawn_app().await;

    let response = reqwest::get(format!("{address}/api"))
        .await
        .expect("requesting the api reference");

    assert_eq!(response.status().as_u16(), 200);
    let content_type = content_type(&response);
    assert!(
        content_type.starts_with("text/html"),
        "expected HTML, got {content_type}"
    );

    let body = response.text().await.expect("reading the page");
    assert!(
        body.contains("Scalar.createApiReference"),
        "the page should be the Scalar shell"
    );
    // Relative, so the page reads the document from whatever host served it.
    // An absolute URL here would pin the docs to one deployment's hostname.
    assert!(
        body.contains(r#""url":"/api-docs/openapi.json""#),
        "the page should point at this server's document, got: {body}"
    );
}

#[tokio::test]
async fn the_ui_reaches_for_nothing_off_this_server() {
    // The reason the bundle is embedded at all: these installations routinely
    // have no route off the LAN. A page served from the binary that then loads
    // its JavaScript — or its webfonts, or an AI assistant — from a CDN is
    // exactly as blank as one that was never embedded, so what is worth pinning
    // is the absence of an external host anywhere in the page rather than the
    // presence of the local one.
    //
    // One of these would matter even with a route off the LAN: left undefined,
    // `proxyUrl` sends every "Try it" request through `proxy.scalar.com`, auth
    // panel and all. See `openapi::scalar_config`.
    let address = spawn_app().await;

    let body = reqwest::get(format!("{address}/api"))
        .await
        .expect("requesting the api reference")
        .text()
        .await
        .expect("reading the page");

    // Three passes, because "off-host" hides in three different places. First
    // the hosts the upstream defaults are known to name — these turn up inside
    // the configuration object as readily as in an attribute, where no amount
    // of markup parsing would find them.
    for host in [
        "cdn.jsdelivr.net",
        "unpkg.com",
        "fonts.googleapis.com",
        "fonts.scalar.com",
        "proxy.scalar.com",
    ] {
        assert!(!body.contains(host), "the page reaches for {host}: {body}");
    }

    // Then the two settings whose host lives inside the bundle rather than
    // here, so there is no name for the pass above to scan for: the webfonts,
    // and the request proxy every "Try it" call is routed through when
    // `proxyUrl` is left undefined. Both are off by being spelled out, so a
    // regression looks like the key going missing — which a test can see and a
    // scan for hostnames cannot.
    for setting in [r#""withDefaultFonts":false"#, r#""proxyUrl":"""#] {
        assert!(
            body.contains(setting),
            "the page does not carry {setting}: {body}"
        );
    }

    // Then every URL the markup actually references, whatever host it names:
    // each must be rooted at `/` and must not be the `//host/path` form, which
    // is an off-host reference that spells no scheme and so passes any check
    // looking for `http`.
    for attribute in ["src=\"", "href=\""] {
        for (at, matched) in body.match_indices(attribute) {
            let url = body[at + matched.len()..]
                .split('"')
                .next()
                .expect("a quoted attribute value");
            assert!(
                url.starts_with('/') && !url.starts_with("//"),
                "the page references {url}, which this server does not serve"
            );
        }
    }

    // And the one thing it does load is served from here.
    let response = reqwest::get(format!("{address}/scalar/scalar.js"))
        .await
        .expect("requesting the bundle");

    assert_eq!(response.status().as_u16(), 200);
    let content_type = content_type(&response);
    assert!(
        content_type.contains("javascript"),
        "expected JavaScript, got {content_type}"
    );
    assert!(
        !response
            .bytes()
            .await
            .expect("reading the bundle")
            .is_empty(),
        "the bundle should not be empty"
    );
}

#[tokio::test]
async fn the_bundle_is_served_compressed_to_a_client_that_takes_it() {
    // The binary stores the bundle gzipped and hands those bytes straight out,
    // which is what makes it a megabyte in the binary rather than four. The
    // check that it is *actually* compressed on the wire is the gzip magic
    // number, because a `Content-Encoding` header is a claim and the two bytes
    // are the thing itself.
    let address = spawn_app().await;

    let response = reqwest::Client::new()
        .get(format!("{address}/scalar/scalar.js"))
        .header("accept-encoding", "gzip, deflate, br")
        .send()
        .await
        .expect("requesting the bundle");

    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(
        header(&response, "content-encoding"),
        "gzip",
        "the bundle should have been served compressed"
    );
    // One URL, two possible bodies, so a cache between here and there has to
    // key on the request header that decides which.
    assert_eq!(header(&response, "vary"), "accept-encoding");

    let body = response.bytes().await.expect("reading the bundle");
    assert_eq!(
        &body[..2],
        &[0x1f, 0x8b],
        "expected a gzip stream, got {:?}",
        &body[..body.len().min(8)]
    );
    assert!(
        body.len() < 2_000_000,
        "the compressed bundle is {} bytes — is it still compressed?",
        body.len()
    );
}

#[tokio::test]
async fn the_bundle_is_inflated_for_a_client_that_refuses_it() {
    // The rare half, and the reason the handler keeps a decompressor at all: a
    // client that names an encoding set gzip is not in gets real JavaScript
    // rather than bytes it cannot read.
    let address = spawn_app().await;

    let response = reqwest::Client::new()
        .get(format!("{address}/scalar/scalar.js"))
        .header("accept-encoding", "identity")
        .send()
        .await
        .expect("requesting the bundle");

    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(
        header(&response, "content-encoding"),
        "",
        "an identity-only client should not have been sent a coding"
    );

    let body = response.text().await.expect("reading the bundle");
    assert!(
        body.contains("createApiReference"),
        "expected the Scalar bundle as plain JavaScript"
    );
}

/// The `Content-Type` of a response, or the empty string if it carries none.
fn content_type(response: &reqwest::Response) -> String {
    header(response, "content-type")
}

/// One header of a response, or the empty string if it carries none — so an
/// absent header and an unreadable one assert the same way a client would see
/// them, rather than needing an `Option` at every call site.
fn header(response: &reqwest::Response, name: &str) -> String {
    response
        .headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned()
}
