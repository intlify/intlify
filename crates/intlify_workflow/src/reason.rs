// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Every reason the experimental commands give, in one registry.
//!
//! A reason is a stable `snake_case` code. The reason of a failure says its
//! class, and the class says the failure's `status` and exit code: a usage
//! error or missing input is `action_required` and exits 2, since the
//! command stopped before it changed anything and other input lets it run;
//! any other failure is `error` and exits 1. It also says whether the same
//! command may do it when it is run again. A reason of an issue or a
//! warning names one problem the failure or the result holds. The codes of
//! the analysis's diagnostics stay as they are, in kebab case, and are not
//! listed here.

/// What kind of reason a reason is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Class {
    /// The command line names something the command does not take.
    Usage,
    /// Something the command needs is not there, or an option names what
    /// is not.
    MissingInput,
    /// The command found what stops it.
    Failed,
    /// Another command came in between, and does not when this one is run
    /// again.
    Overtaken,
}

impl Class {
    /// The `status` of a failure of this class.
    pub(crate) fn status(self) -> &'static str {
        match self {
            Self::Usage | Self::MissingInput => "action_required",
            Self::Failed | Self::Overtaken => "error",
        }
    }

    /// The exit code of a failure of this class.
    pub(crate) fn exit_code(self) -> i32 {
        match self {
            Self::Usage | Self::MissingInput => 2,
            Self::Failed | Self::Overtaken => 1,
        }
    }

    /// Whether the command may succeed when it is run again as it is.
    pub(crate) fn is_retryable(self) -> bool {
        self == Self::Overtaken
    }
}

/// One reason.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Reason {
    /// Its code.
    pub(crate) name: &'static str,
    /// Its class.
    pub(crate) class: Class,
}

macro_rules! reasons {
    ($($id:ident = $name:literal, $class:ident;)*) => {
        $(pub(crate) const $id: Reason = Reason { name: $name, class: Class::$class };)*
        /// Every reason of a failure, in the order they are declared.
        #[cfg(test)]
        pub(crate) const REASONS: &[&Reason] = &[$(&$id),*];
    };
}

reasons! {
    // The command line.
    UNKNOWN_OPTION = "unknown_option", Usage;
    UNKNOWN_COMMAND = "unknown_command", Usage;
    INVALID_ARGUMENTS = "invalid_arguments", Usage;
    // What a command needs.
    CONFIG_MISSING = "config_missing", MissingInput;
    PROFILE_REQUIRED = "profile_required", MissingInput;
    UNKNOWN_PROFILE = "unknown_profile", MissingInput;
    MISSING_PROJECT = "missing_project", MissingInput;
    INVALID_PROJECT = "invalid_project", MissingInput;
    INVALID_LOCALE = "invalid_locale", MissingInput;
    REGISTRY_MISSING = "registry_missing", MissingInput;
    IDENTITY_UPDATE_REQUIRED = "identity_update_required", MissingInput;
    IDENTITY_CHOICE_REQUIRED = "identity_choice_required", MissingInput;
    DECLARATION_MISSING = "declaration_missing", MissingInput;
    WORK_SET_MISSING = "work_set_missing", MissingInput;
    UNKNOWN_PLACE = "unknown_place", MissingInput;
    RELEASE_MISSING = "release_missing", MissingInput;
    // What stops a command.
    INVALID_CONFIG = "invalid_config", Failed;
    CONFIG_EXISTS = "config_exists", Failed;
    CONFIG_IS_AGENTS_FILE = "config_is_agents_file", Failed;
    AGENTS_MARKERS_BROKEN = "agents_markers_broken", Failed;
    AGENTS_NOT_A_FILE = "agents_not_a_file", Failed;
    REGISTRY_EXISTS = "registry_exists", Failed;
    REGISTRY_UNREADABLE = "registry_unreadable", Failed;
    REGISTRY_OUTDATED = "registry_outdated", Failed;
    REGISTRY_CHANGED = "registry_changed", Overtaken;
    REGISTRY_NOT_ADMITTED = "registry_not_admitted", Failed;
    REGISTRY_DOES_NOT_FIT = "registry_does_not_fit", Failed;
    UPDATE_NOT_ADMITTED = "update_not_admitted", Failed;
    INVENTORY_NOT_ADMITTED = "inventory_not_admitted", Failed;
    SOURCES_NOT_RETAINED = "sources_not_retained", Failed;
    SOURCES_NOT_CAPTURED = "sources_not_captured", Failed;
    ANALYSIS_FAILED = "analysis_failed", Failed;
    BLOCKING_DIAGNOSTICS = "blocking_diagnostics", Failed;
    DEFERRED_UNREADABLE = "deferred_unreadable", Failed;
    EDIT_NOT_DERIVED = "edit_not_derived", Failed;
    HOST_REFUSED = "host_refused", Failed;
    CHOICE_NOT_TAKEN = "choice_not_taken", Failed;
    BUILD_FAILED = "build_failed", Failed;
    STORE_UNUSABLE = "store_unusable", Failed;
    WORK_SET_UNREADABLE = "work_set_unreadable", Failed;
    WORK_SET_TOO_LARGE = "work_set_too_large", Failed;
    CANDIDATES_REJECTED = "candidates_rejected", Failed;
    RELEASE_INVALID = "release_invalid", Failed;
    CHECK_FAILED = "check_failed", Failed;
    RELEASE_MISMATCH = "release_mismatch", Failed;
    IO_FAILED = "io_failed", Failed;
}

/// A member of the configuration has the wrong shape or value.
pub(crate) const INVALID_VALUE: &str = "invalid_value";
/// A work set item has no filled candidate.
pub(crate) const CANDIDATE_MISSING: &str = "candidate_missing";
/// A filled entry answers no item that needs a translation now.
pub(crate) const ENTRY_UNSOLICITED: &str = "entry_unsolicited";
/// A filled entry answers a message that has a translation, and does not ask
/// to revise it.
pub(crate) const ENTRY_TRANSLATED: &str = "entry_translated";
/// A filled entry revises a translation that is not the one selected now.
pub(crate) const TRANSLATION_CHANGED: &str = "translation_changed";
/// A filled candidate is not a valid translation of its item.
pub(crate) const CANDIDATE_INVALID: &str = "candidate_invalid";
/// A candidate formats as a number a parameter its source leaves as text.
pub(crate) const NUMBER_FUNCTION_ON_TEXT: &str = "number_function_on_text";
/// A candidate is the same as its source, for a locale of another language.
pub(crate) const CANDIDATE_UNCHANGED: &str = "candidate_unchanged";
/// A warning the build gives as a sentence, without a diagnostic's code.
pub(crate) const BUILD_WARNING: &str = "build_warning";
/// A diagnostic that blocks the analysis, given as a sentence without a
/// diagnostic's code.
pub(crate) const BUILD_ERROR: &str = "build_error";
/// The registry does not say which ID a message has.
pub(crate) const IDENTITY_NOT_ESTABLISHED: &str = "identity_not_established";

/// A requested locale has no translation of a message.
pub(crate) const TRANSLATION_MISSING: &str = "translation_missing";
/// Only a translation of an earlier revision of a message is selected.
pub(crate) const TRANSLATION_STALE: &str = "translation_stale";
/// A translation of a message is selected, and a build refuses it.
pub(crate) const TRANSLATION_INVALID: &str = "translation_invalid";
/// The configuration says what stands in for a translation where nothing
/// may, or lets something stand in and names nothing that would.
pub(crate) const FALLBACK_UNUSED: &str = "fallback_unused";
/// A Release manifest's identity is not the digest of its content.
pub(crate) const IDENTITY_CHANGED: &str = "identity_changed";
/// A Release manifest names a file outside the output.
pub(crate) const FILE_OUTSIDE: &str = "file_outside";
/// A file a Release manifest names is not there.
pub(crate) const FILE_MISSING: &str = "file_missing";
/// A file a Release manifest names cannot be read.
pub(crate) const FILE_UNREADABLE: &str = "file_unreadable";
/// A file's bytes are not the bytes of the digest its Release manifest
/// names.
pub(crate) const FILE_CHANGED: &str = "file_changed";

/// The reasons of one problem an issue or a warning names.
#[cfg(test)]
pub(crate) const DETAILS: &[&str] = &[
    INVALID_VALUE,
    CANDIDATE_MISSING,
    ENTRY_UNSOLICITED,
    ENTRY_TRANSLATED,
    TRANSLATION_CHANGED,
    CANDIDATE_INVALID,
    NUMBER_FUNCTION_ON_TEXT,
    CANDIDATE_UNCHANGED,
    BUILD_WARNING,
    BUILD_ERROR,
    IDENTITY_NOT_ESTABLISHED,
    FALLBACK_UNUSED,
    TRANSLATION_MISSING,
    TRANSLATION_STALE,
    TRANSLATION_INVALID,
    IDENTITY_CHANGED,
    FILE_OUTSIDE,
    FILE_MISSING,
    FILE_UNREADABLE,
    FILE_CHANGED,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_reason_is_one_snake_case_name() {
        let mut names: Vec<&str> = REASONS
            .iter()
            .map(|reason| reason.name)
            .chain(DETAILS.iter().copied())
            .collect();
        for name in &names {
            assert!(
                !name.is_empty()
                    && !name.starts_with('_')
                    && !name.ends_with('_')
                    && !name.contains("__")
                    && name.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
                "{name}"
            );
        }
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count);
    }

    #[test]
    fn the_class_says_the_status_the_exit_code_and_whether_to_run_it_again() {
        for (class, status, code, is_retryable) in [
            (Class::Usage, "action_required", 2, false),
            (Class::MissingInput, "action_required", 2, false),
            (Class::Failed, "error", 1, false),
            (Class::Overtaken, "error", 1, true),
        ] {
            assert_eq!(
                (class.status(), class.exit_code(), class.is_retryable()),
                (status, code, is_retryable),
                "{class:?}"
            );
        }
        assert_eq!(UNKNOWN_OPTION.class, Class::Usage);
        assert_eq!(CONFIG_MISSING.class, Class::MissingInput);
        assert_eq!(INVALID_CONFIG.class, Class::Failed);
        assert_eq!(REGISTRY_CHANGED.class, Class::Overtaken);
    }

    #[test]
    fn the_commands_document_names_each_reason_with_its_exit_code() {
        let document = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../packages/intlify/docs/commands.md"
        ))
        .expect("the package's document of commands is readable");
        let start = document
            .find("| `reason` | Exit code | When |")
            .expect("the document has the table of reasons");
        let table = &document[start..];
        let mut named = Vec::new();
        for row in table
            .lines()
            .skip(2)
            .take_while(|line| line.starts_with('|'))
        {
            let cells: Vec<&str> = row.split('|').map(str::trim).collect();
            for name in cells[1].split('`').skip(1).step_by(2) {
                let reason = REASONS
                    .iter()
                    .find(|reason| reason.name == name)
                    .unwrap_or_else(|| panic!("the document names no reason `{name}`"));
                assert_eq!(reason.class.exit_code().to_string(), cells[2], "{name}");
                named.push(name);
            }
        }
        // Every reason that asks for input is in the table; the others
        // share its last row.
        for reason in REASONS
            .iter()
            .filter(|reason| reason.class.exit_code() == 2)
        {
            assert!(named.contains(&reason.name), "{}", reason.name);
        }
        for detail in DETAILS {
            assert!(table.contains(&format!("`{detail}`")), "{detail}");
        }
    }

    #[test]
    fn the_names_the_guidelines_give_are_used() {
        for (reason, name) in [
            (&UNKNOWN_OPTION, "unknown_option"),
            (&UNKNOWN_COMMAND, "unknown_command"),
            (&INVALID_ARGUMENTS, "invalid_arguments"),
            (&INVALID_CONFIG, "invalid_config"),
            (&MISSING_PROJECT, "missing_project"),
        ] {
            assert_eq!(reason.name, name);
        }
    }
}
