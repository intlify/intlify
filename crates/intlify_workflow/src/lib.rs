// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The experimental local workflow: the steps that read a project's
//! configuration and sources and keep its identity registry, assembled from
//! the authoring, identity and host crates.
//!
//! Everything here runs under the explicitly test-owned context and
//! authority those crates admit, so what it produces is marked as test-owned
//! and cannot feed a production build. The command line reaches it only in a
//! build that enables its experimental feature.
//!
//! - [`config`] reads the identity and locale members of one profile of
//!   `intlify.config.json`, and what may stand in for a translation.
//! - [`sources`] captures the source units under the project's `src`
//!   directory.
//! - [`analysis`] analyzes them into one admitted inventory.
//! - [`imports`] resolves the imports between them.
//! - [`identity`] initializes and updates the registry kept in
//!   `.intlify/registry`.
//! - [`place`] says where a declaration is, for a reader.
//! - [`build`] prepares a Web build without writing anything: the lowered
//!   modules and each locale's generated module.
//! - [`serving`] keeps one such build for all the modules a dev server
//!   serves, and has it prepared again once the project changed.
//! - [`log`] words what a build and a dev server tell of a project: the
//!   warnings, and what they show in another locale than the one requested.
//! - [`release`] pins what a production build reads, gives its modules one
//!   identity, makes its Release manifest, and checks an output against it.
//! - [`translations`] says whether a build can use a translation the Store
//!   holds, for a build and `intlify status` alike.
//! - [`sync`] writes the untranslated messages as a work set, and imports
//!   a filled one into the Store.
//! - [`scaffold`] writes what a project needs before its first update: the
//!   configuration file, an empty registry, and a section of `AGENTS.md`.
//! - [`command`] runs the experimental `init`, `registry`, `sync`, `import`,
//!   `status` and `release` commands from command-line arguments, read from
//!   one table of the commands and their options.
//! - [`help`] makes the help of those commands, as text and as JSON, from
//!   the same table.

pub mod analysis;
mod args;
pub mod build;
pub mod command;
mod compared;
pub mod config;
mod coverage;
mod defer;
mod deferral;
pub mod deferred;
mod describe;
pub mod diagnostics;
pub mod exclude;
mod findings;
mod fit;
pub mod help;
pub mod html;
pub mod identity;
pub mod imports;
pub mod kept;
pub mod kinds;
mod limits;
pub mod log;
mod names;
mod near;
pub mod notes;
pub mod place;
mod project;
mod reason;
pub mod release;
mod remains;
mod replaced;
mod report;
mod sayings;
pub mod scaffold;
mod scope;
pub mod serving;
pub mod sources;
mod status;
pub mod sync;
mod table;
#[cfg(test)]
mod test_support;
mod text;
pub mod top_level;
pub mod translations;
mod units;
