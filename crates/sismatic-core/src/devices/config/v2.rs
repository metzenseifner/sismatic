//! Layout 2 of the `sismatic` section: `schema_version`, `defaults`, `devices`
//! and `groups`. The first layout of the shared inventory; layout 1 is the flat
//! devices file from before it, which nothing reads any more.
//!
//! # Frozen once published
//!
//! A layout is a promise to every file written against it, so after a release
//! ships this module, its *shape* does not change again — and its published
//! schema, `schemas/inventory.v2.schema.json`, is regenerated from these types
//! and compared, so it cannot change unnoticed either.
//!
//! Today the section is spelled with the shared model types ([`Defaults`],
//! [`RawDevice`], [`RawGroup`]), because layout 2 *is* the model. When a later
//! layout changes one of them, copy the version-2 shape of that type into this
//! module first, convert it into the model in [`From<Section> for RawConfig`],
//! and only then change the shared type. The schema test for this layout
//! failing is the signal that a shared type changed under it.

use serde::Deserialize;

use super::{Defaults, RawConfig, RawDevice, RawGroup};

/// The `schema_version` this layout is.
pub const VERSION: u32 = 2;

/// Where this layout's schema is published. The version is in the file name, so
/// a file pinned to version 2 keeps validating after a later layout appears.
pub const SCHEMA_URL: &str = "https://raw.githubusercontent.com/metzenseifner/sismatic/main/crates/sismatic-core/schemas/inventory.v2.schema.json";

/// This layout's JSON Schema, generated from the types below.
pub const SCHEMA: &str = include_str!("../../../schemas/inventory.v2.schema.json");

/// An inventory whose `sismatic` section is at version 2. Every other top-level
/// key belongs to another consumer: there is no `deny_unknown_fields` here, so
/// serde skips them unread.
#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(utoipa::ToSchema))]
pub(super) struct Document {
    pub(super) sismatic: Section,
}

/// The section itself, strict: a key it does not name is an error.
#[derive(Deserialize)]
#[serde(
    deny_unknown_fields,
    expecting = "the `sismatic` section: a mapping with `schema_version: 2`"
)]
#[cfg_attr(feature = "schema", derive(utoipa::ToSchema))]
pub(super) struct Section {
    #[cfg_attr(feature = "schema", schema(inline))]
    schema_version: Version,
    #[serde(default)]
    defaults: Defaults,
    #[serde(default)]
    devices: Vec<RawDevice>,
    #[serde(default)]
    groups: Vec<RawGroup>,
}

impl From<Section> for RawConfig {
    fn from(section: Section) -> Self {
        let Section {
            schema_version: Version,
            defaults,
            devices,
            groups,
        } = section;
        RawConfig {
            defaults,
            devices,
            groups,
        }
    }
}

/// `schema_version: 2`, and nothing else. By the time a section is read with
/// this layout its version has already been read once and chosen it, so the
/// check here never fails in practice; it keeps the type, and the schema
/// generated from it, saying exactly what the layout accepts.
#[derive(Deserialize)]
#[serde(try_from = "u32")]
struct Version;

impl TryFrom<u32> for Version {
    type Error = String;

    fn try_from(found: u32) -> Result<Self, String> {
        if found == VERSION {
            Ok(Version)
        } else {
            Err(format!(
                "expected `schema_version: {VERSION}`, found {found}"
            ))
        }
    }
}

#[cfg(feature = "schema")]
impl utoipa::PartialSchema for Version {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
        utoipa::openapi::ObjectBuilder::new()
            .schema_type(utoipa::openapi::schema::Type::Integer)
            .enum_values(Some([VERSION]))
            .into()
    }
}

#[cfg(feature = "schema")]
impl utoipa::ToSchema for Version {}

/// What the published schema calls each type, and what it says about each type
/// and key. Kept here rather than in doc comments, which are written for whoever
/// maintains the Rust; these are written for whoever edits an inventory.
#[cfg(feature = "schema")]
pub(super) mod schema_text {
    use super::super::inventory::SchemaText;

    pub(in super::super) const TEXT: SchemaText = SchemaText {
        title: "Inventory (sismatic section, schema_version 2)",
        description: "A site's shared device inventory. Each consumer owns one top-level \
            section, including that section's versioning; sismatic reads `sismatic` and skips \
            every other key unread. Only the `sismatic` section is specified here.",
        names: &[
            ("Section", "section"),
            ("Defaults", "defaults"),
            ("RawDevice", "device"),
            ("RawGroup", "group"),
            ("RawBarrier", "barrier"),
        ],
        properties: &[
            (
                "Document",
                "sismatic",
                "Sismatic's section: its own schema_version, and the SIS-capable (Extron \
                 SMP) devices it connects to, with groups over them.",
            ),
            (
                "Section",
                "schema_version",
                "The layout of this section. Other sections of the file version themselves.",
            ),
            (
                "Section",
                "defaults",
                "Inherited by every device that does not set the key itself.",
            ),
            (
                "Section",
                "devices",
                "Every device. `id` and `host` are required; anything else not set here \
                 comes from `defaults`, then from the built-in default.",
            ),
            (
                "Section",
                "groups",
                "Names over existing devices, so a command can address several at once. \
                 Group ids share the device id namespace.",
            ),
            (
                "RawDevice",
                "id",
                "Unique across devices and groups; how every API call addresses this device.",
            ),
            ("RawDevice", "host", "Hostname or IP address."),
            ("RawGroup", "id", "Unique across devices and groups."),
            (
                "RawGroup",
                "devices",
                "Member device ids; each must name an entry in `devices`.",
            ),
            (
                "RawGroup",
                "barrier_timeout_secs",
                "How long a group command waits for every member to be ready. Default: \
                 the slowest member's connect_secs + exchange_secs.",
            ),
            (
                "RawGroup",
                "barrier",
                "What happens when the barrier times out: `fail_batch` fails every member \
                 (default); `dispatch_ready` runs the members that arrived.",
            ),
        ],
        // Said once, of both places a device setting can be written.
        shared_by: &["Defaults", "RawDevice"],
        shared: &[
            ("port", "SIS-over-SSH port. Built-in default: 22023."),
            (
                "username",
                "SSH username. Must be set in `defaults` or on every device.",
            ),
            (
                "password",
                "SSH password. Must be set in `defaults` or on every device.",
            ),
            (
                "connect_secs",
                "Connect timeout in seconds. Built-in default: 5.",
            ),
            (
                "exchange_secs",
                "Per-exchange timeout in seconds. Built-in default: 3.",
            ),
            (
                "eager",
                "Connect at startup and keep the connection warm, rather than on the \
                     first command. Built-in default: false.",
            ),
            (
                "sis_keepalive_secs",
                "While eager and warm, re-issue `Q` this often to hold off the SMP's \
                     idle disconnect; 0 disables. Built-in default: 120.",
            ),
            (
                "eager_retry_secs",
                "While eager but cold, retry connecting this often; 0 disables. \
                     Built-in default: 30.",
            ),
            (
                "cold_backoff_secs",
                "After a failed dial, refuse new ones this long; 0 disables the gate. \
                     Built-in default: 30.",
            ),
            (
                "disabled_fields",
                "Fields this device is declared not to answer, by catalog name (aliases \
                     accepted). Never polled, refused on write. A device's own list replaces \
                     the one in `defaults` rather than adding to it.",
            ),
            (
                "auto_disable_after",
                "Consecutive refusals of one field that take it out of the poll \
                     schedule; 0 disables. Built-in default: 2.",
            ),
            (
                "self_heal_secs",
                "Retry an auto-disabled field this often; 0 never retries. Built-in \
                     default: 0.",
            ),
        ],
    };
}

/// The schema this layout publishes, generated from the types above.
#[cfg(feature = "schema")]
pub(super) fn generate_schema() -> String {
    super::inventory::document_schema::<Document>(VERSION, SCHEMA_URL, &schema_text::TEXT)
}

#[cfg(all(test, feature = "schema"))]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    /// What utoipa reads as required agrees with what serde requires, in both
    /// directions: an object of only the required keys loads, and dropping any
    /// one of them does not. The schema is generated from the same derive, but
    /// by a different reading of it, so this is checked rather than assumed.
    #[test]
    fn required_keys_match_what_the_loader_requires() {
        fn check<T: serde::de::DeserializeOwned>(definition: &Value, sample: Value) {
            let required: Vec<&str> = definition["required"]
                .as_array()
                .expect("a `required` list")
                .iter()
                .map(|key| key.as_str().unwrap())
                .collect();
            let only_required: serde_json::Map<String, Value> = sample
                .as_object()
                .unwrap()
                .iter()
                .filter(|(key, _)| required.contains(&key.as_str()))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            assert_eq!(
                only_required.len(),
                required.len(),
                "the sample lacks a required key"
            );
            serde_json::from_value::<T>(Value::Object(only_required.clone()))
                .expect("the required keys alone load");
            for key in &required {
                let mut without = only_required.clone();
                without.remove(*key);
                assert!(
                    serde_json::from_value::<T>(Value::Object(without)).is_err(),
                    "`{key}` is marked required but the loader accepts its absence"
                );
            }
        }
        let schema: Value = serde_json::from_str(SCHEMA).unwrap();
        let defs = &schema["$defs"];
        check::<Document>(
            &schema,
            json!({ "sismatic": { "schema_version": VERSION } }),
        );
        check::<Section>(
            &defs["section"],
            json!({ "schema_version": VERSION, "devices": [] }),
        );
        check::<RawDevice>(
            &defs["device"],
            json!({ "id": "a", "host": "10.0.0.1", "port": 22023 }),
        );
        check::<RawGroup>(
            &defs["group"],
            json!({ "id": "g", "devices": ["a"], "barrier": "fail_batch" }),
        );
    }
}
