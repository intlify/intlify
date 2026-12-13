// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Which locale identifiers the Web target takes for the engine's `Intl`,
//! compared with what Node's `Intl` does with each.

use std::process::Command;

use intlify_target_web::intl::accepts;
use serde_json::Value;

/// Tags of every form the grammar distinguishes, accepted and refused.
const TAGS: &[&str] = &[
    "en",
    "EN-us",
    "und",
    "sr-Latn-RS",
    "es-419",
    "de-1996",
    "sl-rozaj-biske",
    "abcde",
    "en-0abc",
    "",
    "x-demo",
    "root",
    "i-klingon",
    "1234",
    "Latn-RS",
    "e",
    "abcdefghi",
    "en--US",
    "en-",
    "zh-yue",
    "en-GB-oed",
    "en-US-US",
    "en-abc",
    "de-1996-1996",
    "de-1996-fonipa",
    "de-1996-fonipa-1996",
    "en-t-de-1996-1996",
    "en-u-ca-gregory",
    "en-u-attr-ca-gregory-nu-latn",
    "en-u-ca",
    "en-u-1a",
    "en-u-ca-gregory-ca-buddhist",
    "en-t-de",
    "en-t-h0-hybrid",
    "en-t-de-h0-hybrid-m0-ungegn",
    "en-a-bbb-x-a-b",
    "en-x-1",
    "en-x-demo",
    "en-Latn-US-u-nu-latn-x-a",
    "en-u",
    "en-u-c",
    "en-u-ca-gregory-c",
    "en-u-x-a",
    "en-t",
    "en-t-h0",
    "en-t-0h-hybrid",
    "en-t-x-abc",
    "en-a",
    "en-a-b",
    "en-x",
    "en-x-abcdefghi",
    "en-a-bbb-a-ccc",
    "en-a-bbb-b-ccc",
    "en-u-ca-gregory-U-nu-latn",
];

#[test]
fn the_target_accepts_exactly_the_tags_node_constructs_services_for() {
    let script = "const out = {}\n\
                  for (const tag of process.argv.slice(1)) {\n\
                    try {\n\
                      new Intl.NumberFormat(tag)\n\
                      new Intl.PluralRules(tag)\n\
                      out[tag] = true\n\
                    } catch {\n\
                      out[tag] = false\n\
                    }\n\
                  }\n\
                  console.log(JSON.stringify(out))\n";
    let output = Command::new("node")
        .arg("--input-type=module")
        .arg("-e")
        .arg(script)
        .args(TAGS)
        .output()
        .expect("node runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let node: Value = serde_json::from_slice(&output.stdout).unwrap();
    for tag in TAGS {
        assert_eq!(
            Some(accepts(tag)),
            node[*tag].as_bool(),
            "{tag:?}: the target and Node disagree"
        );
    }
}
