//! The shared inventory document: finding sismatic's section in it, reading
//! that section's `schema_version`, and reading the section with the layout the
//! version names.
//!
//! # Two passes
//!
//! A document is deserialized twice. The first pass reads the top-level keys
//! and the section's `schema_version` and skips everything else; the second
//! reads the section with the layout that version chose — [`v2`](super::v2)
//! today, more as they come. A layout is free to change the section's shape
//! completely, and a file in any supported layout still loads.
//!
//! One pass cannot do this. Serde hands a mapping over in the order it was
//! written, so the version may arrive after the keys whose meaning it decides,
//! and a single pass would have to report a shape error before it knew which
//! shape applied — "invalid type for `devices`" rather than "this file is from
//! a newer sismatic". Buffering the section into a format-neutral value and
//! reading it back would avoid the second parse but lose the line and column
//! every format attaches to its errors. Parsing a configuration file twice
//! costs nothing that matters, so each pass is an ordinary derived
//! `Deserialize`, with its positions intact.
//!
//! [`InventorySource`] is the one thing a caller supplies: something that can
//! be deserialized more than once. Each file format implements it over the
//! text; the Python SDK implements it over a `dict`.
//!
//! # Adding a layout
//!
//! 1. Add a module beside `v2` with its `Document`, `Section`, `VERSION`,
//!    `SCHEMA_URL`, `SCHEMA` and schema text, and a `From<Section>` for
//!    [`RawConfig`].
//! 2. Add a [`SchemaVersion`] variant; the compiler then lists every `match`
//!    that has to learn it, including the one in [`read_section`].
//! 3. Make it [`SchemaVersion::CURRENT`] if exports should write it, and
//!    generate its schema with `UPDATE_SCHEMA=1` (see `schema_tests`).
//!
//! Dropping a layout is removing its variant: a file at that version is then
//! refused as older than this build reads.

use std::fmt;

use serde::Deserialize;
use serde::de::{DeserializeOwned, IgnoredAny};

use super::{RawConfig, v2};

/// A version of the `sismatic` section's layout that this build reads.
///
/// The version of sismatic's section only. Other sections of the same file
/// version themselves, or don't; nothing here reads them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Deserialize)]
#[serde(try_from = "u32")]
#[non_exhaustive]
pub enum SchemaVersion {
    /// The first shared-inventory layout: `defaults`, `devices` and `groups`.
    V2,
}

impl SchemaVersion {
    /// Every layout this build reads, oldest first.
    pub const ALL: &'static [SchemaVersion] = &[SchemaVersion::V2];

    /// The layout this build writes, as in an export.
    pub const CURRENT: SchemaVersion = SchemaVersion::V2;

    /// The `schema_version` a file states for this layout.
    pub const fn number(self) -> u32 {
        match self {
            SchemaVersion::V2 => v2::VERSION,
        }
    }

    /// Where this layout's JSON Schema is published.
    pub const fn schema_url(self) -> &'static str {
        match self {
            SchemaVersion::V2 => v2::SCHEMA_URL,
        }
    }

    /// This layout's JSON Schema, as published at [`schema_url`](Self::schema_url).
    pub const fn schema(self) -> &'static str {
        match self {
            SchemaVersion::V2 => v2::SCHEMA,
        }
    }

    /// The layout's JSON Schema, generated afresh from the types it is read
    /// with, as the text that is published. [`schema`](Self::schema) is this,
    /// committed.
    ///
    /// # Panics
    ///
    /// If the layout's schema text and its types disagree: a description for a
    /// key that no longer exists, or a key with no description. Both are
    /// mistakes in this crate, caught by its tests.
    #[cfg(feature = "schema")]
    pub fn generate_schema(self) -> String {
        match self {
            SchemaVersion::V2 => v2::generate_schema(),
        }
    }
}

impl TryFrom<u32> for SchemaVersion {
    type Error = String;

    fn try_from(found: u32) -> Result<Self, String> {
        SchemaVersion::ALL
            .iter()
            .copied()
            .find(|v| v.number() == found)
            .ok_or_else(|| unsupported_version(found))
    }
}

impl fmt::Display for SchemaVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.number())
    }
}

/// An inventory that can be deserialized more than once, as [`read_section`]
/// needs.
///
/// Implemented by the format loaders over file text. Implement it to read an
/// inventory from anything else serde can deserialize from.
pub trait InventorySource {
    /// The deserializer's own error, positions and all.
    type Error: fmt::Display;

    /// Deserialize the whole document as a `T`.
    fn deserialize<T: DeserializeOwned>(&self) -> Result<T, Self::Error>;
}

/// The `sismatic` section of the inventory `source` holds, in whichever
/// supported layout it is written, as the version-neutral [`RawConfig`].
///
/// Every other top-level key is skipped unread. Fails if the section is
/// missing, states no `schema_version` or one this build does not read, or does
/// not match its layout.
///
/// Deserializes `source` twice: once for the section's `schema_version` alone,
/// then again with the layout it names. The version decides what the rest of
/// the section means, and it may be written after the keys it governs, so a
/// file from a newer sismatic is refused as newer, not as malformed. Each pass is an
/// ordinary serde deserialization, so its errors keep their line and column.
pub fn read_section<S: InventorySource>(source: &S) -> Result<RawConfig, S::Error> {
    let Probe(version) = source.deserialize()?;
    match version {
        SchemaVersion::V2 => source
            .deserialize::<v2::Document>()
            .map(|d| d.sismatic.into()),
    }
}

// ---- the first pass ------------------------------------------------------

/// What the first pass learns: the layout the section is written in.
#[derive(Deserialize)]
#[serde(try_from = "TopLevel")]
struct Probe(SchemaVersion);

/// The document's top level, as the first pass reads it. No
/// `deny_unknown_fields`, because every other key is another consumer's. The
/// keys of the pre-v2 layout are named only so that a file in it is refused with
/// directions rather than a bare "missing".
#[derive(Deserialize)]
struct TopLevel {
    // Present-but-null is a section that says nothing, not an absent one, so it
    // is handed to `SectionProbe` (which refuses it) instead of becoming `None`.
    #[serde(default, deserialize_with = "present")]
    sismatic: Option<SectionProbe>,
    defaults: Option<IgnoredAny>,
    devices: Option<IgnoredAny>,
    device: Option<IgnoredAny>,
    groups: Option<IgnoredAny>,
    group: Option<IgnoredAny>,
}

fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

impl TryFrom<TopLevel> for Probe {
    type Error = String;

    fn try_from(top: TopLevel) -> Result<Self, String> {
        if let Some(SectionProbe(version)) = top.sismatic {
            return Ok(Probe(version));
        }
        let pre_v2 = [
            ("defaults", top.defaults.is_some()),
            ("devices", top.devices.is_some()),
            ("device", top.device.is_some()),
            ("groups", top.groups.is_some()),
            ("group", top.group.is_some()),
        ]
        .into_iter()
        .find_map(|(key, seen)| seen.then_some(key));
        Err(match pre_v2 {
            Some(key) => format!(
                "missing the `sismatic` section (found a top-level `{key}`, which is the \
                 pre-v2 layout){}",
                pre_v2_directions()
            ),
            None => format!(
                "missing the `sismatic` section. Schema: {}",
                SchemaVersion::CURRENT.schema_url()
            ),
        })
    }
}

/// The section, as the first pass reads it: its version, and no other key.
#[derive(Deserialize)]
#[serde(try_from = "SectionKeys")]
struct SectionProbe(SchemaVersion);

#[derive(Deserialize)]
#[serde(expecting = "the `sismatic` section: a mapping with a `schema_version`")]
struct SectionKeys {
    schema_version: Option<SchemaVersion>,
}

impl TryFrom<SectionKeys> for SectionProbe {
    type Error = String;

    fn try_from(keys: SectionKeys) -> Result<Self, String> {
        keys.schema_version.map(SectionProbe).ok_or_else(|| {
            format!(
                "the `sismatic` section is missing `schema_version`; this build reads {}{}",
                readable(),
                pre_v2_directions()
            )
        })
    }
}

// ---- what a refusal says -------------------------------------------------

/// The versions this build reads, as a refusal states them.
fn readable() -> String {
    match SchemaVersion::ALL {
        [only] => format!("`schema_version: {only}`"),
        several => {
            let numbers: Vec<String> = several.iter().map(ToString::to_string).collect();
            format!("`schema_version` {}", numbers.join(", "))
        }
    }
}

/// Why a `schema_version` this build does not read is refused.
fn unsupported_version(found: u32) -> String {
    let oldest = SchemaVersion::ALL[0].number();
    let newest = SchemaVersion::ALL[SchemaVersion::ALL.len() - 1].number();
    if found > newest {
        format!(
            "`sismatic.schema_version: {found}` is newer than this build, which reads {}; \
             upgrade sismatic to read this file",
            readable()
        )
    } else if found < oldest {
        let directions = if found < v2::VERSION {
            pre_v2_directions()
        } else {
            format!(". Schema: {}", SchemaVersion::CURRENT.schema_url())
        };
        format!(
            "`sismatic.schema_version: {found}` is an older layout this build no longer reads; \
             it reads {}{directions}",
            readable()
        )
    } else {
        format!(
            "`sismatic.schema_version: {found}` is not a layout this build reads; it reads {}. \
             Schema: {}",
            readable(),
            SchemaVersion::CURRENT.schema_url()
        )
    }
}

/// How to turn a pre-v2 devices file into layout 2.
fn pre_v2_directions() -> String {
    let v = v2::VERSION;
    format!(
        ". To migrate a pre-v2 devices file, move `defaults`, `devices` and `groups` under a \
         top-level `sismatic` key and add `schema_version: {v}` beside them (TOML: \
         `[sismatic]` with `schema_version = {v}`, then `[sismatic.defaults]`, \
         `[[sismatic.devices]]`, `[[sismatic.groups]]`); the singular `device` and `group` \
         are no longer accepted. Schema: {}",
        v2::SCHEMA_URL
    )
}

// ---- schema generation ---------------------------------------------------

/// What a layout's published schema says, beyond the structure its types give.
///
/// Every type and key name here is the Rust one, as utoipa names it; `names`
/// says what each type is called in the published schema.
#[cfg(feature = "schema")]
pub(super) struct SchemaText {
    pub title: &'static str,
    pub description: &'static str,
    /// `(Rust type, published name)`.
    pub names: &'static [(&'static str, &'static str)],
    /// `(Rust type, key, description)`.
    pub properties: &'static [(&'static str, &'static str, &'static str)],
    /// Types that share the keys in `shared`, and so their descriptions.
    pub shared_by: &'static [&'static str],
    /// `(key, description)` for every type in `shared_by`.
    pub shared: &'static [(&'static str, &'static str)],
}

/// The JSON Schema (2020-12) of the document type `T`, with `text` applied, as
/// pretty-printed JSON text.
///
/// The structure — types, required keys, `additionalProperties`, enums, ranges
/// — is utoipa's reading of the serde derive, so it cannot disagree with what
/// the loader accepts. Then four mechanical changes:
///
/// - references move from OpenAPI's `#/components/schemas/` to `#/$defs/`;
/// - utoipa's descriptions, which are the types' rustdoc, are replaced with
///   `text`, written for someone editing an inventory;
/// - OpenAPI's integer `format`s (`int32`, `uint64`, …), which JSON Schema
///   does not define, are dropped; the ranges they imply are already there as
///   `minimum` and `maximum`;
/// - types are renamed per `text.names`.
///
/// Uses only constructs draft-07 validators treat the same way (no
/// `prefixItems`, `unevaluated*`, `dependentSchemas`; `$defs` is reached only
/// through JSON pointers), so an editor that predates 2020-12 still validates
/// with it. The flake check holds the schema to that.
#[cfg(feature = "schema")]
pub(super) fn document_schema<T: utoipa::ToSchema>(
    version: u32,
    url: &str,
    text: &SchemaText,
) -> String {
    use std::collections::BTreeMap;

    use serde::Serialize;
    use serde_json::{Map, Value, json};

    let mut defs: BTreeMap<String, Value> = BTreeMap::new();
    let mut collected = Vec::new();
    T::schemas(&mut collected);
    for (name, schema) in collected {
        defs.insert(
            name,
            serde_json::to_value(schema).expect("a schema is JSON"),
        );
    }
    let root_name = T::name().into_owned();
    defs.insert(
        root_name.clone(),
        serde_json::to_value(T::schema()).expect("a schema is JSON"),
    );

    let rename = |name: &str| -> String {
        text.names
            .iter()
            .find(|(rust, _)| *rust == name)
            .map_or(name, |(_, published)| published)
            .to_owned()
    };
    for schema in defs.values_mut() {
        tidy(schema, &|reference| {
            let name = reference
                .strip_prefix("#/components/schemas/")
                .unwrap_or_else(|| panic!("an unexpected reference `{reference}`"));
            format!("#/$defs/{}", rename(name))
        });
    }

    let mut describe = |def: &str, key: &str, description: &str| {
        let property = defs
            .get_mut(def)
            .and_then(|d| d.get_mut("properties"))
            .and_then(|p| p.get_mut(key))
            .unwrap_or_else(|| {
                panic!("the schema text describes `{def}.{key}`, which is not a key")
            });
        property["description"] = json!(description);
    };
    for (def, key, description) in text.properties {
        describe(def, key, description);
    }
    for def in text.shared_by {
        for (key, description) in text.shared {
            describe(def, key, description);
        }
    }
    let undescribed: Vec<String> = defs
        .iter()
        .flat_map(|(def, schema)| {
            schema["properties"]
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(_, p)| p.get("description").is_none())
                .map(move |(key, _)| format!("{def}.{key}"))
        })
        .collect();
    assert!(
        undescribed.is_empty(),
        "the schema text has no description for {undescribed:?}"
    );

    /// The published document, its identifying keys first; serde_json would
    /// otherwise sort `$defs` above `$schema`.
    #[derive(Serialize)]
    struct Published<'a> {
        #[serde(rename = "$schema")]
        dialect: &'a str,
        #[serde(rename = "$id")]
        id: &'a str,
        /// For whoever opens the file, not whoever validates with it: JSON
        /// Schema's maintainer note, which validators and editors ignore.
        #[serde(rename = "$comment")]
        comment: String,
        title: &'a str,
        description: &'a str,
        #[serde(flatten)]
        root: Map<String, Value>,
        #[serde(rename = "$defs")]
        defs: Map<String, Value>,
    }

    let root = match defs.remove(&root_name) {
        Some(Value::Object(root)) => root,
        _ => panic!("the document is an object"),
    };
    assert!(
        root["properties"]["sismatic"].is_object(),
        "layout {version}'s document has a `sismatic` key"
    );
    let published = Published {
        dialect: "https://json-schema.org/draft/2020-12/schema",
        id: url,
        // Says where to make a change, not how to regenerate: an older
        // layout's file is frozen and is never regenerated.
        comment: format!(
            "Generated from the types in crates/sismatic-core/src/devices/config/v{version}.rs, \
             and checked against them by sismatic-core's tests. Do not edit this file; \
             change those types or their schema text instead."
        ),
        title: text.title,
        description: text.description,
        root,
        defs: defs
            .into_iter()
            .map(|(name, schema)| (rename(&name), schema))
            .collect(),
    };
    serde_json::to_string_pretty(&published).expect("a schema is JSON") + "\n"
}

/// Walk one schema, and the schemas nested in it, dropping utoipa's
/// descriptions and integer formats and rewriting each `$ref`. Structural, so
/// a *property* named `description` or `format` would survive.
#[cfg(feature = "schema")]
fn tidy(schema: &mut serde_json::Value, rewrite: &dyn Fn(&str) -> String) {
    use serde_json::Value;

    let Value::Object(map) = schema else {
        return;
    };
    map.remove("description");
    if matches!(map.get("format"), Some(Value::String(f)) if f.starts_with("int") || f.starts_with("uint"))
    {
        map.remove("format");
    }
    if let Some(Value::String(reference)) = map.get_mut("$ref") {
        *reference = rewrite(reference);
    }
    for (key, child) in map.iter_mut() {
        match key.as_str() {
            "properties" | "$defs" => {
                for nested in child
                    .as_object_mut()
                    .into_iter()
                    .flat_map(|m| m.values_mut())
                {
                    tidy(nested, rewrite);
                }
            }
            "items" | "additionalProperties" | "not" => tidy(child, rewrite),
            "oneOf" | "anyOf" | "allOf" => {
                for nested in child.as_array_mut().into_iter().flatten() {
                    tidy(nested, rewrite);
                }
            }
            _ => {}
        }
    }
}

/// Each published schema is the one its layout's types generate. The current
/// layout's is regenerated on request; an older layout's never is, because it
/// is a promise already made to files in the field.
#[cfg(all(test, feature = "schema"))]
mod schema_tests {
    use serde_json::Value;

    use super::*;

    #[test]
    fn every_published_schema_is_the_one_its_types_generate() {
        for &version in SchemaVersion::ALL {
            let generated = version.generate_schema();
            if generated == version.schema() {
                continue;
            }
            let path = format!(
                "{}/schemas/inventory.v{version}.schema.json",
                env!("CARGO_MANIFEST_DIR")
            );
            if version == SchemaVersion::CURRENT {
                if std::env::var_os("UPDATE_SCHEMA").is_some() {
                    std::fs::write(&path, generated).unwrap();
                    continue;
                }
                panic!(
                    "{path} is out of date with the types it is generated from. Regenerate it \
                     with `nix run .#update-inventory-schema`, or without Nix \
                     `UPDATE_SCHEMA=1 cargo test -p sismatic-core --lib published_schema`"
                );
            }
            panic!(
                "layout {version} is published and frozen, but the schema its types generate \
                 has changed, so a type it shares with a later layout was changed under it. \
                 Copy that type's version-{version} shape into `devices/config/v{version}.rs` \
                 (see that module's docs) instead of regenerating {path}"
            );
        }
    }

    #[test]
    fn each_schema_names_its_url_and_version_and_leaves_other_sections_open() {
        for &version in SchemaVersion::ALL {
            let schema: Value = serde_json::from_str(version.schema()).unwrap();
            assert_eq!(schema["$id"], version.schema_url());
            assert_eq!(
                schema["$defs"]["section"]["properties"]["schema_version"]["enum"],
                serde_json::json!([version.number()])
            );
            assert_eq!(schema["required"], serde_json::json!(["sismatic"]));
            assert_ne!(schema["additionalProperties"], Value::Bool(false));
            assert_eq!(
                schema["$defs"]["section"]["additionalProperties"],
                Value::Bool(false),
                "the section is strict in the loader, so it is strict in the schema"
            );
        }
    }
}
