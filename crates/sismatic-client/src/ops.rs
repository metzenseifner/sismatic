//! Every operation a front-end offers, declared once.
//!
//! A front-end projects this table rather than spelling the operations again:
//! `sisctl` takes its help text from [`Operation::summary`], `sisctl mcp` takes
//! its tool names, descriptions and safety hints from here, and the flake's
//! coverage check reads it (through `sisctl catalog ops -o json`) to prove two
//! things: that every route the server publishes is reached by some operation
//! or excluded by name, and that the Python SDK offers every operation.
//!
//! The names are `noun.verb`, the shape of the CLI (`sisctl record start`), and
//! become MCP tool names with the dot as an underscore (`record_start`).

use serde::Serialize;

/// What an operation does to the world, coarsely enough to decide who may run it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Effect {
    /// Reads only; nothing changes anywhere.
    Read,
    /// Changes something a caller can change back. `idempotent` is the MCP
    /// sense: repeating the call with the same arguments changes nothing more.
    Write { idempotent: bool },
    /// Ends something that cannot be resumed (a reboot ends a take; a removal
    /// cancels queued writes; a config patch can shrink retention), so a
    /// front-end asks before doing it and an agent needs it allowed by name.
    Destructive { idempotent: bool },
}

impl Effect {
    #[must_use]
    pub const fn is_read(self) -> bool {
        matches!(self, Self::Read)
    }

    #[must_use]
    pub const fn is_destructive(self) -> bool {
        matches!(self, Self::Destructive { .. })
    }

    #[must_use]
    pub const fn is_idempotent(self) -> bool {
        match self {
            Self::Read => true,
            Self::Write { idempotent } | Self::Destructive { idempotent } => idempotent,
        }
    }
}

/// One route, as the OpenAPI document spells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Route {
    pub method: &'static str,
    pub path: &'static str,
}

/// One operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Operation {
    /// `noun.verb`.
    pub name: &'static str,
    /// One line, for CLI help and MCP tool descriptions.
    pub summary: &'static str,
    pub effect: Effect,
    /// The name `sisctl mcp --allow` takes to expose a destructive operation.
    /// `None` for every operation that is not destructive.
    pub allow: Option<&'static str>,
    /// The routes it calls.
    pub routes: &'static [Route],
}

impl Operation {
    /// The MCP tool name: the dot as an underscore.
    #[must_use]
    pub fn tool_name(&self) -> String {
        self.name.replace('.', "_")
    }
}

/// Routes the server publishes that no operation reaches, each on purpose.
pub const EXCLUDED_ROUTES: &[(Route, &str)] = &[];

macro_rules! route {
    ($m:literal $p:literal) => {
        Route {
            method: $m,
            path: $p,
        }
    };
}

const READ: Effect = Effect::Read;
const WRITE: Effect = Effect::Write { idempotent: false };
const WRITE_IDEMPOTENT: Effect = Effect::Write { idempotent: true };
const DESTRUCTIVE: Effect = Effect::Destructive { idempotent: false };
const DESTRUCTIVE_IDEMPOTENT: Effect = Effect::Destructive { idempotent: true };

/// The whole table, in the order `sisctl` lists it.
pub const OPERATIONS: &[Operation] = &[
    // ---- service
    Operation {
        name: "health",
        summary: "Check that sismatic-server is up",
        effect: READ,
        allow: None,
        routes: &[route!("GET" "/health_check")],
    },
    Operation {
        name: "version",
        summary: "Show the client and server versions",
        effect: READ,
        allow: None,
        routes: &[],
    },
    // ---- catalogs
    Operation {
        name: "catalog.reads",
        summary: "List the fields the server can read, with their aliases",
        effect: READ,
        allow: None,
        routes: &[route!("GET" "/v1/reads")],
    },
    Operation {
        name: "catalog.writes",
        summary: "List the commands, metadata fields and settings the server can write",
        effect: READ,
        allow: None,
        routes: &[route!("GET" "/v1/writes")],
    },
    // ---- reads
    Operation {
        name: "fleet.devices",
        summary: "Show the latest reads across the fleet, one row per device",
        effect: READ,
        allow: None,
        routes: &[route!("GET" "/v1/reads/devices")],
    },
    Operation {
        name: "fleet.groups",
        summary: "Show each group's fields and whether its members agree",
        effect: READ,
        allow: None,
        routes: &[route!("GET" "/v1/reads/groups")],
    },
    Operation {
        name: "read.fields",
        summary: "Show the latest read of every field of a device or group",
        effect: READ,
        allow: None,
        routes: &[
            route!("GET" "/v1/reads/devices/{id}/fields"),
            route!("GET" "/v1/reads/groups/{id}/fields"),
        ],
    },
    Operation {
        name: "read.field",
        summary: "Show the latest read of one field of a device or group, with its timestamp",
        effect: READ,
        allow: None,
        routes: &[
            route!("GET" "/v1/reads/devices/{id}/fields/{field}"),
            route!("GET" "/v1/reads/groups/{id}/fields/{field}"),
        ],
    },
    Operation {
        name: "read.history",
        summary: "Show the stored history of one field of a device or group",
        effect: READ,
        allow: None,
        routes: &[
            route!("GET" "/v1/reads/devices/{id}/fields/{field}/history"),
            route!("GET" "/v1/reads/groups/{id}/fields/{field}/history"),
        ],
    },
    // ---- recording
    Operation {
        name: "record.start",
        summary: "Start recording on a device or group, and wait for the outcome",
        effect: WRITE,
        allow: None,
        routes: &[
            route!("POST" "/v1/writes/devices/{id}/recording/start"),
            route!("POST" "/v1/writes/groups/{id}/recording/start"),
        ],
    },
    Operation {
        name: "record.stop",
        summary: "Stop the recording on a device or group, and wait for the outcome",
        effect: WRITE,
        allow: None,
        routes: &[
            route!("POST" "/v1/writes/devices/{id}/recording/stop"),
            route!("POST" "/v1/writes/groups/{id}/recording/stop"),
        ],
    },
    Operation {
        name: "record.pause",
        summary: "Pause the recording on a device or group, and wait for the outcome",
        effect: WRITE,
        allow: None,
        routes: &[
            route!("POST" "/v1/writes/devices/{id}/recording/pause"),
            route!("POST" "/v1/writes/groups/{id}/recording/pause"),
        ],
    },
    Operation {
        name: "record.status",
        summary: "Show the recording state the server has accepted for a device or group",
        effect: READ,
        allow: None,
        routes: &[
            route!("GET" "/v1/writes/devices/{id}/recording"),
            route!("GET" "/v1/writes/groups/{id}/recording"),
        ],
    },
    Operation {
        name: "meta.set",
        summary: "Write a metadata field (e.g. title) on a device or group; refused while recording",
        effect: WRITE_IDEMPOTENT,
        allow: None,
        routes: &[
            route!("PUT" "/v1/writes/devices/{id}/metadata/{field}"),
            route!("PUT" "/v1/writes/groups/{id}/metadata/{field}"),
        ],
    },
    Operation {
        name: "setting.set",
        summary: "Write a device setting on a device or group",
        effect: WRITE_IDEMPOTENT,
        allow: None,
        routes: &[
            route!("PUT" "/v1/writes/devices/{id}/settings/{field}"),
            route!("PUT" "/v1/writes/groups/{id}/settings/{field}"),
        ],
    },
    Operation {
        name: "reboot",
        summary: "Reboot a device or every member of a group; refused while recording",
        effect: DESTRUCTIVE,
        allow: Some("reboot"),
        routes: &[
            route!("POST" "/v1/writes/devices/{id}/reboot"),
            route!("POST" "/v1/writes/groups/{id}/reboot"),
        ],
    },
    // ---- following writes
    Operation {
        name: "write.inspect",
        summary: "Show one write and where it has got to",
        effect: READ,
        allow: None,
        routes: &[route!("GET" "/v1/writes/{id}")],
    },
    Operation {
        name: "write.wait",
        summary: "Wait until writes settle, and show their outcome",
        effect: READ,
        allow: None,
        routes: &[route!("GET" "/v1/writes/{id}")],
    },
    Operation {
        name: "write.history",
        summary: "List the writes submitted to a device or group, newest first",
        effect: READ,
        allow: None,
        routes: &[
            route!("GET" "/v1/writes/devices/{id}/history"),
            route!("GET" "/v1/writes/groups/{id}/history"),
        ],
    },
    // ---- inventory
    Operation {
        name: "device.list",
        summary: "List the configured devices and their connection status",
        effect: READ,
        allow: None,
        routes: &[route!("GET" "/v1/inventory/devices")],
    },
    Operation {
        name: "device.inspect",
        summary: "Show one device's configuration and latest reads",
        effect: READ,
        allow: None,
        routes: &[route!("GET" "/v1/inventory/devices/{id}")],
    },
    Operation {
        name: "device.add",
        summary: "Add a device to the running inventory",
        effect: WRITE,
        allow: None,
        routes: &[route!("POST" "/v1/inventory/devices")],
    },
    Operation {
        name: "device.update",
        summary: "Replace a device's configuration",
        effect: WRITE_IDEMPOTENT,
        allow: None,
        routes: &[route!("PUT" "/v1/inventory/devices/{id}")],
    },
    Operation {
        name: "device.rm",
        summary: "Remove a device; its queued writes are canceled",
        effect: DESTRUCTIVE,
        allow: Some("inventory"),
        routes: &[route!("DELETE" "/v1/inventory/devices/{id}")],
    },
    Operation {
        name: "group.list",
        summary: "List the configured groups and their members",
        effect: READ,
        allow: None,
        routes: &[route!("GET" "/v1/inventory/groups")],
    },
    Operation {
        name: "group.inspect",
        summary: "Show one group",
        effect: READ,
        allow: None,
        routes: &[route!("GET" "/v1/inventory/groups/{id}")],
    },
    Operation {
        name: "group.add",
        summary: "Add a group of existing devices",
        effect: WRITE,
        allow: None,
        routes: &[route!("POST" "/v1/inventory/groups")],
    },
    Operation {
        name: "group.update",
        summary: "Replace a group's members or barrier",
        effect: WRITE_IDEMPOTENT,
        allow: None,
        routes: &[route!("PUT" "/v1/inventory/groups/{id}")],
    },
    Operation {
        name: "group.rm",
        summary: "Remove a group; its member devices stay",
        effect: DESTRUCTIVE_IDEMPOTENT,
        allow: Some("inventory"),
        routes: &[route!("DELETE" "/v1/inventory/groups/{id}")],
    },
    Operation {
        name: "inventory.export",
        summary: "Print the running inventory as a devices file",
        effect: READ,
        allow: None,
        routes: &[route!("GET" "/v1/inventory/config/export")],
    },
    Operation {
        name: "inventory.reset",
        summary: "Drop every runtime inventory change and go back to the devices file",
        effect: DESTRUCTIVE_IDEMPOTENT,
        allow: Some("inventory"),
        routes: &[route!("POST" "/v1/inventory/config/reset")],
    },
    // ---- server config
    Operation {
        name: "config.show",
        summary: "Show the settings the server is running under",
        effect: READ,
        allow: None,
        routes: &[route!("GET" "/v1/config")],
    },
    Operation {
        name: "config.patch",
        summary: "Change some server settings (polling, retention, relay); may shrink stored history",
        effect: DESTRUCTIVE_IDEMPOTENT,
        allow: Some("config"),
        routes: &[route!("PATCH" "/v1/config")],
    },
    Operation {
        name: "config.reload",
        summary: "Read the server's config file again",
        effect: WRITE_IDEMPOTENT,
        allow: None,
        routes: &[route!("POST" "/v1/config/reload")],
    },
];

/// The operation named `name`, if any.
#[must_use]
pub fn operation(name: &str) -> Option<&'static Operation> {
    OPERATIONS.iter().find(|op| op.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn names_and_routes_are_unique_where_they_must_be() {
        let names: BTreeSet<_> = OPERATIONS.iter().map(|op| op.name).collect();
        assert_eq!(names.len(), OPERATIONS.len(), "duplicate operation name");
        for op in OPERATIONS {
            assert_eq!(
                op.allow.is_some(),
                op.effect.is_destructive(),
                "{}: destructive <=> needs an allow name",
                op.name
            );
            assert!(
                op.name.chars().all(|c| c.is_ascii_lowercase() || c == '.'),
                "{}: names are lowercase noun.verb",
                op.name
            );
        }
    }

    #[test]
    fn a_route_that_changes_something_is_never_under_a_read() {
        for op in OPERATIONS.iter().filter(|op| op.effect.is_read()) {
            for route in op.routes {
                assert_eq!(route.method, "GET", "{} reads but calls {route:?}", op.name);
            }
        }
    }
}
