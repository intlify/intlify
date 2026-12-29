// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! How the JSON a state keeps is laid out in its file: a line for each member
//! of an object, and one for each item of a list with all that is in it. So a
//! change to one item is a change to one line, and a list of thousands takes
//! about half of what it does with each member on a line of its own.
//!
//! Only white space between tokens is added, and all of it is left out again
//! when the file is read. The bytes a reader gets are those that were sealed,
//! whatever a tool did to the layout.

/// Which bytes of a JSON text are within a string, from its opening quote to
/// what comes before its closing one.
#[derive(Default)]
struct Strings {
    is_open: bool,
    is_escaped: bool,
}

impl Strings {
    /// Whether `byte`, the next of the text, is within a string.
    fn hold(&mut self, byte: u8) -> bool {
        if self.is_escaped {
            self.is_escaped = false;
        } else if byte == b'"' {
            self.is_open = !self.is_open;
        } else if self.is_open && byte == b'\\' {
            self.is_escaped = true;
        }
        self.is_open
    }
}

/// `json`, which has no white space between its tokens, laid out in lines.
pub(super) fn laid_out(json: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(json.len() + json.len() / 8);
    let mut strings = Strings::default();
    // The brackets open on lines of their own, and how many are open within
    // an item, or an empty object or list, which stay on their line.
    let (mut open, mut within) = (Vec::new(), 0_usize);
    for (at, &byte) in json.iter().enumerate() {
        if strings.hold(byte) {
            out.push(byte);
            continue;
        }
        match byte {
            b'{' | b'[' => {
                out.push(byte);
                let is_empty = matches!(json.get(at + 1), Some(b'}' | b']'));
                if is_empty || open.last() == Some(&b'[') {
                    within += 1;
                } else {
                    open.push(byte);
                    end_line(&mut out, open.len());
                }
            }
            b'}' | b']' if within > 0 => {
                within -= 1;
                out.push(byte);
            }
            b'}' | b']' => {
                open.pop();
                end_line(&mut out, open.len());
                out.push(byte);
            }
            b',' if within == 0 => {
                out.push(byte);
                end_line(&mut out, open.len());
            }
            b':' if within == 0 => out.extend(b": "),
            _ => out.push(byte),
        }
    }
    out.push(b'\n');
    out
}

/// End a line, and indent the next by `depth`.
fn end_line(out: &mut Vec<u8>, depth: usize) {
    out.push(b'\n');
    out.extend(std::iter::repeat_n(b' ', depth * 2));
}

/// `json` without the white space between its tokens.
pub(super) fn sealed(json: &[u8]) -> Vec<u8> {
    let mut strings = Strings::default();
    json.iter()
        .copied()
        .filter(|&byte| strings.hold(byte) || !matches!(byte, b' ' | b'\n' | b'\r' | b'\t'))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(bytes: &[u8]) -> &str {
        std::str::from_utf8(bytes).unwrap()
    }

    #[test]
    fn each_member_and_each_item_has_a_line() {
        let json = br#"{"kind":"inventory","body":{"units":[{"unit":"a","at":[1,2]},{"unit":"b","at":[]}],"none":[],"empty":{}},"n":1}"#;
        assert_eq!(
            text(&laid_out(json)),
            r#"{
  "kind": "inventory",
  "body": {
    "units": [
      {"unit":"a","at":[1,2]},
      {"unit":"b","at":[]}
    ],
    "none": [],
    "empty": {}
  },
  "n": 1
}
"#
        );
    }

    #[test]
    fn what_a_string_holds_is_no_bracket_and_no_white_space() {
        let json = br#"{"a":"{[ , : ]}","b":"\"{ \\","c":[" [ ","\\"]}"#;
        assert_eq!(
            text(&laid_out(json)),
            r#"{
  "a": "{[ , : ]}",
  "b": "\"{ \\",
  "c": [
    " [ ",
    "\\"
  ]
}
"#
        );
        assert_eq!(text(&sealed(&laid_out(json))), text(json));
    }

    #[test]
    fn a_value_that_is_no_object_is_one_line() {
        for json in ["null", "\"a b\"", "12", "[]", "{}"] {
            assert_eq!(text(&laid_out(json.as_bytes())), format!("{json}\n"));
        }
    }

    #[test]
    fn whatever_the_layout_the_bytes_are_those_that_were_sealed() {
        let json =
            r#"{"kind":"a","body":{"list":[{"text":"é \u00e9\n  x"},1.50,-0,true],"none":null}}"#;
        let laid_out = laid_out(json.as_bytes());
        let one_line = json.replace(",\"", " ,\t\"");
        let other_ends = text(&laid_out).replace('\n', "\r\n");
        for layout in [text(&laid_out), json, &one_line, &other_ends] {
            assert_eq!(text(&sealed(layout.as_bytes())), json, "{layout}");
        }
    }
}
