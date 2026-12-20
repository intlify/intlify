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

pub(crate) fn top_level_help() -> String {
    let mut help = concat!(
        "Usage: intlify [options] [command]\n",
        "\n",
        "Commands:\n",
        "  messages                    Analyze and emit project message resources.\n",
        "  fmt                         Format source and resource files.\n",
        "  lint                        Lint source and resource files (not available yet).\n",
        "  check                       Run project checks (not available yet).\n",
    )
    .to_owned();
    // A build with the `experimental` feature has these commands, its own
    // `init` among them; any other build keeps `init` reserved.
    #[cfg(not(feature = "experimental"))]
    help.push_str(
        "  init                        Scaffold project configuration (not available yet).\n",
    );
    #[cfg(feature = "experimental")]
    help.push_str(concat!(
        "\n",
        "Experimental commands:\n",
        "  init                        Create the configuration file and an empty identity registry.\n",
        "  identity                    Keep the project's identity registry.\n",
        "  sync                        Write the untranslated messages to a work set.\n",
        "  import                      Validate the filled work set into the Store.\n",
        "  status                      Show each message and the state of its translations.\n",
        "\n",
        "  Run `init` once. After editing UI text, run `identity update`. To translate, run\n",
        "  `sync`, fill each candidate in .intlify/work-set.json, and run `import`. `status` shows\n",
        "  what is left to translate. Then build.\n",
    ));
    help.push_str(concat!(
        "\n",
        "Options:\n",
        "  -h, --help                 Show help.\n",
        "  -V, --version              Show version.\n",
        "      --config <path>        Use an explicit project config path.\n",
        "      --reporter <text|json> Select the output reporter.\n"
    ));
    help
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
