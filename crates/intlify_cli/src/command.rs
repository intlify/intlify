// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Static command metadata and user-facing help text.
//!
//! This module owns the reserved command vocabulary, temporary availability
//! requirements, and canonical help strings. Argument parsing and command
//! execution remain with their respective modules.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ReservedCommand {
    pub(crate) name: &'static str,
    // Temporary metadata for explaining why a reserved command is unavailable.
    // Remove it when concrete command implementations replace the placeholder.
    pub(crate) required_phase: &'static str,
    pub(crate) requires: &'static [&'static str],
}

pub(crate) fn reserved_command(name: &'static str) -> ReservedCommand {
    match name {
        "lint" => ReservedCommand {
            name,
            required_phase: "3C",
            requires: &[],
        },
        "check" | "init" => ReservedCommand {
            name,
            required_phase: "3B+3C",
            requires: &["fmt", "lint"],
        },
        _ => unreachable!("reserved command names are parsed before routing"),
    }
}

pub(crate) const fn reserved_messages_prune() -> ReservedCommand {
    ReservedCommand {
        name: "messages.prune",
        required_phase: "M5",
        requires: &[],
    }
}

/// The help of the command line, with the experimental commands from their
/// table of commands and options.
#[cfg(feature = "experimental")]
pub(crate) fn top_level_help() -> String {
    intlify_workflow::help::root(OTHERS)
}

/// The commands this crate runs itself, and the options only they take, as
/// the help of the command line lists them beside the experimental ones.
#[cfg(feature = "experimental")]
pub(crate) const OTHERS: intlify_workflow::help::Others<'static> = intlify_workflow::help::Others {
    commands: &[
        ("messages", "Analyze and emit project message resources"),
        ("fmt", "Format source and resource files"),
        ("lint", "Lint source and resource files (not available yet)"),
        ("check", "Run project checks (not available yet)"),
    ],
    options: &[("--reporter <text|json>", "Select the output reporter")],
};

/// The help of the command line, which keeps `init` reserved.
#[cfg(not(feature = "experimental"))]
pub(crate) fn top_level_help() -> String {
    concat!(
        "Usage: intlify [options] [command]\n",
        "\n",
        "Commands:\n",
        "  messages                    Analyze and emit project message resources.\n",
        "  fmt                         Format source and resource files.\n",
        "  lint                        Lint source and resource files (not available yet).\n",
        "  check                       Run project checks (not available yet).\n",
        "  init                        Scaffold project configuration (not available yet).\n",
        "\n",
        "Options:\n",
        "  -h, --help                 Show help.\n",
        "  -V, --version              Show version.\n",
        "      --config <path>        Use an explicit project config path.\n",
        "      --reporter <text|json> Select the output reporter.\n"
    )
    .to_owned()
}

pub(crate) fn messages_help() -> String {
    concat!(
        "Usage: intlify messages <command> [options]\n",
        "\n",
        "Commands:\n",
        "  emit                        Analyze and emit configured delivery targets.\n",
        "  prune                       Reserved for future catalog pruning.\n",
        "\n",
        "Options:\n",
        "      --config <path>        Use an explicit project config path.\n",
        "      --reporter <text|json> Select the output reporter.\n",
        "  -h, --help                 Show help.\n",
        "  -V, --version              Show version.\n"
    )
    .to_owned()
}

pub(crate) fn messages_emit_help() -> String {
    concat!(
        "Usage: intlify messages emit [options]\n",
        "\n",
        "Options:\n",
        "      --target <name>        Emit one exact configured delivery target.\n",
        "      --check                Check output freshness without mutation.\n",
        "      --config <path>        Use an explicit project config path.\n",
        "      --reporter <text|json> Select the output reporter.\n",
        "  -h, --help                 Show help.\n",
        "  -V, --version              Show version.\n"
    )
    .to_owned()
}

pub(crate) fn fmt_help() -> String {
    concat!(
        "Usage: intlify fmt [options] [paths...]\n",
        "\n",
        "Options:\n",
        "      --mode <standard|preserve> Select formatting mode.\n",
        "      --check                    Check whether files are formatted.\n",
        "      --list-different           Print paths that would be formatted.\n",
        "      --stdin-filepath <path>    Format stdin as the given virtual path.\n",
        "      --ignore-path <path>       Read additional ignore patterns.\n",
        "      --config <path>            Use an explicit project config path.\n",
        "      --reporter <text|json>     Select the output reporter.\n",
        "  -h, --help                     Show help.\n",
        "  -V, --version                  Show version.\n"
    )
    .to_owned()
}

pub(crate) fn reserved_help(command: &str) -> String {
    let extra = if command == "init" {
        "\nThis command is reserved for future config scaffolding.\n"
    } else {
        "\n"
    };

    format!(
        "Usage: intlify {command} [options]\n\nThe {command} command is reserved but not available in this release.{extra}"
    )
}
