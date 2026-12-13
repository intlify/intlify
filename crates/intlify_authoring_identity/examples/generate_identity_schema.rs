// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Regenerate or check the committed registry schemas.
//!
//! This is a contributor entry point, not a product command. It writes only the
//! artifacts this crate owns and performs no other filesystem work.

use std::path::PathBuf;
use std::process::ExitCode;

use intlify_authoring::schema::format_schema;
use intlify_authoring_identity::schema::COMMITTED_SCHEMAS;
use intlify_dev_support::{settle, Comparison, Mode};

fn main() -> ExitCode {
    let Some(mode) = Mode::from_env("generate_identity_schema") else {
        return ExitCode::FAILURE;
    };

    let mut failed = false;
    for schema in &COMMITTED_SCHEMAS {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(schema.path);
        let Ok(rendered) = (schema.generate)().and_then(format_schema) else {
            eprintln!("the schema for {} could not be generated", path.display());
            failed = true;
            continue;
        };
        // Compare decoded values: the repository formatter owns the committed
        // file's layout, so a byte comparison would report a formatting
        // difference as a stale schema.
        failed |= !settle(mode, &path, rendered.as_bytes(), Comparison::Json).is_settled();
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
