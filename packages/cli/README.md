# @intlify/cli

The `@intlify/cli` package provides the public `intlify` command for Intlify MessageFormat 2 tooling.

`intlify fmt` formats MF2 files (`.mf2`) and MF2 read from stdin with the native formatter. It supports write mode, `--check`, `--list-different`, `--stdin-filepath`, `--mode standard|preserve`, `--ignore-path`, and `--reporter json`.

`lint`, `check`, and `init` remain reserved command names. Invoking those commands in this release returns a `command_not_ready` operational error.

## Install

```sh
npm install --save-dev @intlify/cli
```

The package resolves the `@intlify/cli-native` native package for the current platform and forwards all command line behavior to the native Rust CLI binary.

## Config Schema

The project config schema is published at:

```text
@intlify/cli/schema/config.schema.json
```

Use it from `intlify.config.json`:

```json
{
  "$schema": "./node_modules/@intlify/cli/schema/config.schema.json",
  "fmt": {
    "mode": "standard",
    "ignorePatterns": ["dist/**", "node_modules/**"]
  },
  "lint": {}
}
```

`intlify.config.jsonc` is also supported when comments or trailing commas are useful:

```jsonc
{
  "$schema": "./node_modules/@intlify/cli/schema/config.schema.json",
  "fmt": {
    "mode": "standard",
    "ignorePatterns": []
  },
  // Linter options are not available yet.
  "lint": {}
}
```

## Formatter Limitations

- only MF2 files and stdin are formatted; a JSON file or another file named directly is reported as an unsupported input, and directory or glob walks pass it over
- line wrapping is not supported
- formatter ignore directives inside MF2 files are not supported
- range formatting is not supported
- `.editorconfig` is not loaded

## Formatter Benchmarks

Local formatter benchmark tooling lives in `tools/format-bench`.

```sh
vp run format-bench#bench
vp run format-bench#bench:smoke
```

The benchmark result schema is validated, but timing thresholds are not used as CI gates. Parser N-API, formatter N-API, formatter WASM, and CLI artifacts are built in release mode. Cold-start stages are reported separately from warm measurements. Warm API timings run in one process after unmeasured warm-up calls, while CLI timings retain fresh-process startup on every iteration and are labeled accordingly. wasm-pack downloads its build tools into the workspace cache before measurements begin.
