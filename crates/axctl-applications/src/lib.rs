//! Desktop-entry application catalog: parsing, search/scoring, launch
//! (including D-Bus activation seam and terminal wrapping), usage
//! tracking, and directory watching.

pub mod activator;
pub mod catalog;
pub mod exec;
pub mod parse;
pub mod usage;

pub use activator::dbus_activator;
pub use catalog::{Activator, Catalog, SearchResult, WatchHandle};
pub use usage::{Usage, UsageStore};

use serde::Serialize;

/// One desktop action of an application entry.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Action {
    pub id: String,
    pub name: String,
    pub exec: String,
}

/// A parsed `.desktop` application entry.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Entry {
    pub id: String,
    pub path: String,
    pub name: String,
    #[serde(
        rename = "genericName",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub generic_name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comment: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub exec: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    #[serde(rename = "mimeTypes", default, skip_serializing_if = "Vec::is_empty")]
    pub mime_types: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<Action>,
    #[serde(
        rename = "workingDirectory",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub working_directory: String,
    #[serde(
        rename = "startupWMClass",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub startup_wm_class: String,
    #[serde(rename = "tryExec", default, skip_serializing_if = "String::is_empty")]
    pub try_exec: String,
    #[serde(rename = "dbusActivatable", default, skip_serializing_if = "is_false")]
    pub dbus_activatable: bool,
    #[serde(rename = "noDisplay", default, skip_serializing_if = "is_false")]
    pub no_display: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub terminal: bool,
    #[serde(rename = "onlyShowIn", default, skip_serializing_if = "Vec::is_empty")]
    pub only_show_in: Vec<String>,
    #[serde(rename = "notShowIn", default, skip_serializing_if = "Vec::is_empty")]
    pub not_show_in: Vec<String>,
}

fn is_false(v: &bool) -> bool {
    !*v
}
