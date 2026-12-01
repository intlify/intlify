// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The formal Snapshot a binding submits of a value that overruns a
//! `bootstrapOnly.snapshot` bound: the canonical tree with the terminal
//! marker in place of the first overrun and no node after it (D15:868;
//! Decision 015-199), and the submitted form of a canonical tree. The
//! benchmark builds its Snapshot edges with it, and the conformance suite
//! its Resolver Cases at a Snapshot bound.

use crate::artifacts::count;
use crate::boundary::snapshot::{SubmittedMarker, SubmittedNode};
use crate::input_limits::Bound;
use crate::snapshot::{Marker, Node, SnapshotBound, SnapshotCounts, BOOTSTRAP_LIMIT_EXCEEDED};

/// A frame's tag and `U64` payload length (D15:874).
const HEADER: u64 = 9;

/// Where a node sits in the container that holds it.
#[derive(Clone)]
pub(crate) enum Slot {
    Element(usize),
    Member(String),
}

/// The tree at `root` with the terminal marker of `bound`, its witness
/// `limit + 1`, at the first overrun and no node after it in traversal
/// order (D15:868; 015-199). `None` when the tree fits.
pub(crate) fn overrun(root: Node, bound: SnapshotBound, limit: Bound) -> Option<Node> {
    let path = first_overrun(&root, bound, limit.get())?;
    let witness = limit.get() + 1;
    let marker = Node::Marker(Marker::BootstrapLimitExceeded { bound, witness });
    place(root, &path, marker)
}

/// The tree at `root` with `node` at `path` and no node after it in
/// traversal order: of each container on the way, the members after the one
/// on the way are dropped, and so is all the node it replaces held. Followed
/// down in a loop, and what is dropped is released without recursion (plan
/// 025 decision #298).
pub(crate) fn place(mut root: Node, path: &[Slot], node: Node) -> Option<Node> {
    let mut at = &mut root;
    for slot in path {
        at = match (at, slot) {
            (Node::Array(elements), Slot::Element(index)) => {
                elements.truncate(index + 1);
                elements.get_mut(*index)?
            }
            (Node::Object(members), Slot::Member(key)) => {
                let mut after = members.split_off(key.as_str());
                let value = after.remove(key)?;
                members.entry(key.clone()).or_insert(value)
            }
            _ => return None,
        };
    }
    *at = node;
    Some(root)
}

/// The path to where a binding inspecting the tree at `root` in traversal
/// order, each edge before the node it holds, finds the first overrun of
/// `bound` at `limit`, each unit counted as the bound's row counts it
/// (D15:868, 1797-1805): the node that overruns it, the edge for a
/// collection entry or traversal unit, and for a key the object that owns
/// it, as no Snapshot key can be a marker (D15:4042). `None` when the tree
/// fits. Walked without recursion, each visited node's place kept to read a
/// path back (plan 025 decision #298).
fn first_overrun(root: &Node, bound: SnapshotBound, limit: u64) -> Option<Vec<Slot>> {
    let over = |counts: &SnapshotCounts| {
        counts
            .by_bound()
            .into_iter()
            .any(|(each, count)| each == bound && count > limit)
    };
    let mut counts = SnapshotCounts::default();
    // Each visited node's parent and place in it; the root has none.
    let mut places: Vec<Option<(usize, Slot)>> = Vec::new();
    let mut pending = vec![(root, 1, None::<(usize, Slot)>)];
    while let Some((node, depth, held)) = pending.pop() {
        if let Some((parent, slot)) = &held {
            counts.collection_entries += 1;
            counts.traversal_units += 1;
            if over(&counts) {
                let mut path = path(&places, *parent);
                path.push(slot.clone());
                return Some(path);
            }
            if let Slot::Member(key) = slot {
                counts.envelope_canonical_bytes += HEADER + string(&mut counts, key);
                if over(&counts) {
                    return Some(path(&places, *parent));
                }
            }
        }
        places.push(held);
        let at = places.len() - 1;
        counts.nodes += 1;
        counts.traversal_units += 1;
        counts.depth = counts.depth.max(depth);
        let payload = match node {
            Node::Null | Node::Boolean(_) => 0,
            Node::Number(_) | Node::Array(_) | Node::Object(_) => 8,
            Node::String(text) => string(&mut counts, text),
            Node::Marker(marker) => {
                let record = count(marker.record().len());
                counts.rejected_markers += 1;
                counts.single_marker_canonical_bytes =
                    counts.single_marker_canonical_bytes.max(HEADER + record);
                record
            }
        };
        counts.envelope_canonical_bytes += HEADER + payload;
        if over(&counts) {
            return Some(path(&places, at));
        }
        let place = |slot| Some((at, slot));
        match node {
            Node::Array(elements) => {
                let held = elements.iter().enumerate().rev();
                pending.extend(
                    held.map(|(index, each)| (each, depth + 1, place(Slot::Element(index)))),
                );
            }
            Node::Object(members) => {
                let held = members.iter().rev();
                pending.extend(
                    held.map(|(key, each)| (each, depth + 1, place(Slot::Member(key.clone())))),
                );
            }
            _ => {}
        }
    }
    None
}

/// The path to the node visited at `at`, read back through each parent.
fn path(places: &[Option<(usize, Slot)>], mut at: usize) -> Vec<Slot> {
    let mut path = Vec::new();
    while let Some((parent, slot)) = &places[at] {
        path.push(slot.clone());
        at = *parent;
    }
    path.reverse();
    path
}

/// Count a string or key's UTF-8 bytes and return their number.
fn string(counts: &mut SnapshotCounts, text: &str) -> u64 {
    let bytes = count(text.len());
    counts.total_string_bytes += bytes;
    counts.single_string_bytes = counts.single_string_bytes.max(bytes);
    bytes
}

/// The submitted form of a canonical tree, each object's members in key
/// order. Built without recursion, each node after the nodes it holds,
/// which a preorder walk that takes the last member first lists after it
/// (plan 025 decision #298).
pub(crate) fn submit(root: &Node) -> Option<SubmittedNode> {
    let mut preorder = Vec::new();
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        preorder.push(node);
        match node {
            Node::Array(elements) => pending.extend(elements),
            Node::Object(members) => pending.extend(members.values()),
            _ => {}
        }
    }
    let mut built = Vec::new();
    for node in preorder.into_iter().rev() {
        let value = match node {
            Node::Null => SubmittedNode::Null,
            Node::Boolean(value) => SubmittedNode::Boolean(*value),
            Node::Number(number) => SubmittedNode::Number(number.get()),
            Node::String(text) => SubmittedNode::String(text.as_bytes().to_vec()),
            Node::Array(elements) => {
                SubmittedNode::Array(built.split_off(built.len() - elements.len()))
            }
            Node::Object(members) => {
                let values = built.split_off(built.len() - members.len());
                let keys = members.keys().map(|key| key.as_bytes().to_vec());
                SubmittedNode::Object(keys.zip(values).collect())
            }
            Node::Marker(marker) => {
                let (reason, bound, witness) = match *marker {
                    Marker::Rejected(reason) => (reason.id(), None, None),
                    Marker::BootstrapLimitExceeded { bound, witness } => {
                        (BOOTSTRAP_LIMIT_EXCEEDED, Some(bound.path()), Some(witness))
                    }
                };
                SubmittedNode::Marker(SubmittedMarker {
                    reason: reason.to_owned(),
                    bound,
                    witness,
                })
            }
        };
        built.push(value);
    }
    built.pop()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::boundary::snapshot::{read_report, SnapshotReport};
    use crate::resolver::capability::SnapshotLimits;
    use crate::snapshot::{from_json, MarkerReason};

    /// Snapshot bounds with room for every tree here, but `bound` at `limit`.
    fn bounded(bound: SnapshotBound, limit: Bound) -> SnapshotLimits {
        let room = Bound::new(1 << 30).unwrap();
        let at = |each| if each == bound { limit } else { room };
        SnapshotLimits {
            max_nodes: at(SnapshotBound::Nodes),
            max_depth: at(SnapshotBound::Depth),
            max_collection_entries: at(SnapshotBound::CollectionEntries),
            max_total_string_bytes: at(SnapshotBound::TotalStringBytes),
            max_single_string_bytes: at(SnapshotBound::SingleStringBytes),
            max_rejected_markers: at(SnapshotBound::RejectedMarkers),
            max_envelope_canonical_bytes: at(SnapshotBound::EnvelopeCanonicalBytes),
            max_single_marker_canonical_bytes: at(SnapshotBound::SingleMarkerCanonicalBytes),
            max_traversal_units: at(SnapshotBound::TraversalUnits),
        }
    }

    fn object(members: Vec<(&str, Node)>) -> Node {
        Node::Object(
            members
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value))
                .collect(),
        )
    }

    fn terminal(bound: SnapshotBound, witness: u64) -> Node {
        Node::Marker(Marker::BootstrapLimitExceeded { bound, witness })
    }

    /// `host`'s Snapshot with `bound` at `limit` is `expected`, which is
    /// submitted and admitted under that bound.
    fn builds(host: Node, bound: SnapshotBound, limit: u64, expected: &Node) {
        let limit = Bound::new(limit).unwrap();
        let built = overrun(host, bound, limit).expect("the value overruns the bound");
        assert!(built == *expected, "{bound:?}");
        let report = SnapshotReport::Formal {
            root: submit(&built).unwrap(),
            digest: built.digest(),
        };
        let admitted = read_report(Some(&report), &bounded(bound, limit)).unwrap();
        assert!(*admitted.root() == *expected, "{bound:?}");
    }

    /// D15:868, 1797-1805, 4042: inspecting in traversal order, each edge
    /// before the node it holds, the binding puts the terminal marker where
    /// the first node overruns a bound, where the first edge overruns a
    /// collection entry or traversal unit, and, for a key that overruns a
    /// string bound or the envelope, where the object that owns the key is,
    /// and keeps nothing after it; the boundary admits each. Where the marker
    /// frames too long for the bound, it still takes the place of the first
    /// overrun. A tree within the bound has none.
    #[test]
    fn the_terminal_marker_takes_the_place_of_the_first_overrun() {
        use SnapshotBound as B;

        let cycle = || Node::Marker(Marker::Rejected(MarkerReason::Cycle));
        let host = || from_json(&json!({ "a": [1, [2, 3]], "b": 4 }));
        let held = |marker| object(vec![("a", Node::Array(vec![from_json(&json!(1)), marker]))]);
        // The fourth node, the third edge, and the sixth and seventh units:
        // the edge to the inner array, then the array.
        builds(host(), B::Nodes, 3, &held(terminal(B::Nodes, 4)));
        let entries = terminal(B::CollectionEntries, 3);
        builds(host(), B::CollectionEntries, 2, &held(entries));
        for (limit, witness) in [(5, 6), (6, 7)] {
            let units = terminal(B::TraversalUnits, witness);
            builds(host(), B::TraversalUnits, limit, &held(units));
        }
        assert!(overrun(host(), B::Nodes, Bound::new(7).unwrap()).is_none());
        let deep = from_json(&json!({ "a": { "b": { "c": null } }, "d": 1 }));
        let level = object(vec![("b", terminal(B::Depth, 3))]);
        builds(deep, B::Depth, 2, &object(vec![("a", level)]));
        let keys = from_json(&json!({ "a": { "bc": 1, "de": 2 }, "f": "g" }));
        let total = terminal(B::TotalStringBytes, 5);
        builds(keys, B::TotalStringBytes, 4, &object(vec![("a", total)]));
        let single = || terminal(B::SingleStringBytes, 3);
        builds(
            from_json(&json!({ "abc": 1 })),
            B::SingleStringBytes,
            2,
            &single(),
        );
        let strings = from_json(&json!(["ab", "cde", "f"]));
        let expected = Node::Array(vec![from_json(&json!("ab")), single()]);
        builds(strings, B::SingleStringBytes, 2, &expected);
        let markers = Node::Array(vec![cycle(), Node::Null, cycle(), cycle()]);
        let third = terminal(B::RejectedMarkers, 3);
        let expected = Node::Array(vec![cycle(), Node::Null, cycle(), third]);
        builds(markers, B::RejectedMarkers, 2, &expected);
        // A string that frames longer than the marker in its place.
        let long = || Node::Array(vec![Node::String("a".repeat(200))]);
        let bytes = SnapshotCounts::of(&long()).envelope_canonical_bytes;
        let envelope = Node::Array(vec![terminal(B::EnvelopeCanonicalBytes, bytes)]);
        builds(long(), B::EnvelopeCanonicalBytes, bytes - 1, &envelope);
        // A key that takes the envelope past 240 bytes with its frame, at 253.
        let key = "x".repeat(200);
        let keyed = object(vec![(
            "a",
            object(vec![(key.as_str(), from_json(&json!(1)))]),
        )]);
        let owner = object(vec![("a", terminal(B::EnvelopeCanonicalBytes, 241))]);
        builds(keyed, B::EnvelopeCanonicalBytes, 240, &owner);
        // The second member's edge, with the key it holds.
        let pair = || {
            object(vec![
                ("a", from_json(&json!(1))),
                ("b", from_json(&json!(2))),
            ])
        };
        let second = terminal(B::CollectionEntries, 2);
        let expected = object(vec![("a", from_json(&json!(1))), ("b", second)]);
        builds(pair(), B::CollectionEntries, 1, &expected);
        // A boolean frames nine bytes past the null's, at 35 of 52, and the
        // second marker frames 34 bytes; the marker of either bound frames
        // longer, so the boundary would refuse each.
        let at = |host, bound, limit| overrun(host, bound, Bound::new(limit).unwrap());
        let scalars = from_json(&json!([null, true, 1.5]));
        let envelope = Node::Array(vec![Node::Null, terminal(B::EnvelopeCanonicalBytes, 31)]);
        assert!(at(scalars, B::EnvelopeCanonicalBytes, 30).is_some_and(|built| built == envelope));
        let unsupported = Node::Marker(Marker::Rejected(MarkerReason::UnsupportedType));
        let frames = Node::Array(vec![cycle(), unsupported]);
        let single = Node::Array(vec![cycle(), terminal(B::SingleMarkerCanonicalBytes, 31)]);
        let built = at(frames, B::SingleMarkerCanonicalBytes, 30);
        assert!(built.is_some_and(|built| built == single));
    }

    /// Plan 025 decision #298: a value far deeper than any recipe's has its
    /// first overrun found, the marker put in its place, and its Snapshot
    /// submitted with no recursion over its depth.
    #[test]
    fn a_deep_values_first_over_is_built_without_recursion() {
        const LEVELS: u64 = 100_000;
        let mut host = Node::Null;
        for _ in 0..LEVELS {
            host = Node::Array(vec![host]);
        }
        // The null at the bottom is the last node.
        let limit = Bound::new(LEVELS).unwrap();
        let built = overrun(host, SnapshotBound::Nodes, limit).unwrap();
        let report = SnapshotReport::Formal {
            root: submit(&built).unwrap(),
            digest: built.digest(),
        };
        let bounds = bounded(SnapshotBound::Nodes, limit);
        let admitted = read_report(Some(&report), &bounds).unwrap();
        let counts = SnapshotCounts::of(admitted.root());
        let found = (counts.nodes, counts.depth, counts.rejected_markers);
        assert_eq!(found, (LEVELS + 1, LEVELS + 1, 1));
    }
}
