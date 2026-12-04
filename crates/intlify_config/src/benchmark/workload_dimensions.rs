// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The dimensions of the representative workload matrix a benchmark profile
//! selects its cases from, as this owner's benchmark profile has them.
//!
//! A dimension applies where cases of the Workload Profile, or execution
//! states the profile declares, carry it, and those are named. One that does
//! not apply carries the reason, which says what does not happen in this
//! profile.

/// One dimension, by a short name, and whether the profile has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Dimension {
    pub(super) name: &'static str,
    pub(super) applicability: Applicability,
}

/// Whether the profile has a dimension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Applicability {
    /// The dimension applies, and these carry it.
    Applies(&'static [Carrier]),
    /// The dimension does not apply, for the reason given.
    NotApplicable(&'static str),
}

/// What carries a dimension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Carrier {
    /// A case of the Workload Profile, by its ID.
    Case(&'static str),
    /// Every case of the Workload Profile.
    EveryCase,
    /// Every case the bound registry holds at a bound's exact or first-over
    /// edge.
    BoundEdges,
    /// An execution state the profile declares: a field and its value.
    State(StateField, &'static str),
}

/// A field of the execution state a case runs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StateField {
    Process,
    Engine,
    InitialPreparation,
    ScratchReuse,
}

const fn applies(name: &'static str, carriers: &'static [Carrier]) -> Dimension {
    Dimension {
        name,
        applicability: Applicability::Applies(carriers),
    }
}

const fn not_applicable(name: &'static str, reason: &'static str) -> Dimension {
    Dimension {
        name,
        applicability: Applicability::NotApplicable(reason),
    }
}

/// Every dimension of the matrix, in its order.
#[rustfmt::skip]
pub(super) static DIMENSIONS: [Dimension; 30] = {
    use Carrier::{BoundEdges, Case, EveryCase, State};
    use StateField as S;
    [
        not_applicable("fresh-process",
            "Every case runs in the harness's one existing process, whose compiled core is \
             already loaded: no case starts a process, and no interval includes a process \
             start."),
        applies("reused-process", &[State(S::Process, "reused-process")]),
        applies("fresh-and-reused-engine", &[
            State(S::Engine, "fresh"),
            State(S::Engine, "reused"),
        ]),
        not_applicable("absent-preparation",
            "Each case prepares and checks its input before its start mark, so no interval \
             begins with its preparation absent; a fresh resolver or locale engine is built \
             from input already resident."),
        applies("resident-preparation", &[State(S::InitialPreparation, "resident")]),
        not_applicable("cache-miss-and-hit",
            "The resolver keeps no cache, so every case runs with the cache disabled, and no \
             lookup misses or hits."),
        not_applicable("runtime-compilation-states",
            "The core is native code compiled ahead of time, with no interpreter or JIT, so \
             no case runs in another runtime-compilation state."),
        not_applicable("managed-heap-states",
            "The core runs on no managed heap, so no garbage collection precedes or runs \
             during any case."),
        not_applicable("rerun-and-local-edit",
            "No project cache or incremental rerun exists: each invocation resolves its \
             inputs whole, and replaying a retained input set resolves it whole again, with \
             no cache, unchanged rerun, or edit."),
        applies("fresh-scratch-allocation", &[State(S::ScratchReuse, "fresh")]),
        not_applicable("input-derived-preallocation",
            "No case declares a preallocation: whatever capacity the resolver reserves as it \
             works is no state of the case."),
        not_applicable("reset-reused-scratch-workspace",
            "The resolver has no scratch workspace to reset and reuse: each invocation works \
             in storage of its own."),
        not_applicable("caller-owned-reusable-output",
            "No interface takes an output buffer from its caller to reuse: each interval \
             hands back a new output, so every case's output buffer is fresh or absent."),
        not_applicable("owned-convenience-output",
            "No interface has a convenience form beside one that writes into a caller's \
             buffer: each interval hands its caller one new output, whose buffer is recorded \
             as caller-owned and fresh, or as absent, and no other ownership is recorded."),
        not_applicable("batch-sizes-and-sequential-threshold",
            "Each invocation resolves one configuration synchronously on the calling thread: \
             there is no batch interface and no scheduler, so no batch size or sequential \
             threshold varies."),
        applies("short-common-input", &[
            Case("file-materialization/minimal"),
            Case("structural-analysis/minimal"),
            Case("profile-selection/minimal/app"),
            Case("locale-policy-resolution/locale-policy-resolution/minimal"),
        ]),
        applies("long-literal-runs", &[
            Case("file-materialization/long-string"),
            Case("file-materialization/padded-bytes"),
            Case("structural-analysis/long-string"),
            Case("programmatic-snapshot-admission/snapshot/long-string"),
        ]),
        applies("unicode-heavy-input", &[Case("file-materialization/unicode-heavy")]),
        applies("escape-and-syntax-heavy-input", &[
            Case("file-materialization/escape-heavy"),
            Case("file-materialization/nested-array"),
        ]),
        applies("diagnostic-heavy-input", &[
            Case("structural-analysis/dense-invalid"),
            Case("locale-policy-resolution/locale-policy-resolution/policy-dense"),
            Case("entry-evidence/evidence/dense"),
            Case("file-entry-complete-workflow/workflow/dense/reused"),
        ]),
        applies("resource-limit-boundaries", &[BoundEdges]),
        applies("one-large-aggregate-input", &[
            Case("file-materialization/many-values"),
            Case("structural-analysis/many-profiles"),
            Case("resource-policy-bootstrap/resource-policy/many-artifacts"),
            Case("target-and-group-resolution/target-and-group/many-targets"),
        ]),
        not_applicable("many-small-files-or-messages",
            "An invocation resolves exactly one configuration entry, so no case submits a set \
             of many small files or messages."),
        applies("synthetic-primitive-fixture", &[EveryCase]),
        not_applicable("real-repository-or-product-fixture",
            "Every input is a finite fixture this owner fixes, built in memory or compiled \
             in: no case reads a repository or a product's files."),
        applies("core-only-operation", &[EveryCase]),
        not_applicable("host-boundary-inclusive-operation",
            "Every interval works in memory on inputs acquired before its start mark: file \
             reads and live-host inspection stay outside it, and a programmatic case starts \
             from an inert Snapshot."),
        applies("transfer-representations", &[
            Case("file-materialization/minimal"),
            Case("programmatic-snapshot-admission/snapshot/minimal"),
            Case("file-entry-complete-workflow/workflow/storefront/reused"),
            Case("programmatic-entry-complete-workflow/programmatic-workflow/storefront/reused"),
        ]),
        not_applicable("eager-and-lazy-host-materialization",
            "No host binding exists: a programmatic case submits an inert Snapshot built \
             before its start mark, so no host value is materialized, eagerly or lazily, \
             inside an interval."),
        not_applicable("complete-and-pruned-output-sets",
            "The resolver generates no output set and no delivery unit, so no case has an \
             output set to complete or prune, or a delivery topology."),
    ]
};

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use crate::benchmark::bounds::{Edge, REGISTRY};
    use crate::benchmark::cases::registry::Registry;
    use crate::benchmark::cases::{Declaration, LimitEdge};
    use crate::benchmark::descriptor::Execution;
    use crate::benchmark::profile::AdmittedProfile;

    use super::*;

    /// The value `field` has in `execution`.
    fn state(field: StateField, execution: &Execution) -> &str {
        match field {
            StateField::Process => &execution.process_state,
            StateField::Engine => &execution.engine_state,
            StateField::InitialPreparation => &execution.initial_preparation_state,
            StateField::ScratchReuse => &execution.scratch_reuse_state,
        }
    }

    fn carriers() -> impl Iterator<Item = &'static Carrier> {
        DIMENSIONS
            .iter()
            .filter_map(|dimension| match dimension.applicability {
                Applicability::Applies(carriers) => Some(carriers),
                Applicability::NotApplicable(_) => None,
            })
            .flatten()
    }

    #[test]
    fn each_dimension_is_named_once_and_carried_or_has_a_reason() {
        let mut names = BTreeSet::new();
        let (mut applying, mut not_applying) = (0, 0);
        for dimension in &DIMENSIONS {
            assert!(
                !dimension.name.is_empty()
                    && dimension
                        .name
                        .bytes()
                        .all(|byte| byte.is_ascii_lowercase() || byte == b'-'),
                "{dimension:?}"
            );
            assert!(names.insert(dimension.name), "{dimension:?}");
            match dimension.applicability {
                Applicability::Applies(carriers) => {
                    assert!(!carriers.is_empty(), "{dimension:?}");
                    for (index, carrier) in carriers.iter().enumerate() {
                        assert!(!carriers[..index].contains(carrier), "{dimension:?}");
                    }
                    applying += 1;
                }
                Applicability::NotApplicable(reason) => {
                    // A sentence on what does not happen here.
                    assert!(
                        !reason.trim().is_empty() && reason.ends_with('.'),
                        "{dimension:?}"
                    );
                    not_applying += 1;
                }
            }
        }
        assert_eq!((applying, not_applying), (14, 16));
    }

    #[test]
    fn each_named_case_is_a_case_of_the_workload_profile() {
        let registry = Registry::load().expect("the Workload Profile is admitted");
        let ids: BTreeSet<String> = registry.declarations().map(Declaration::id).collect();
        assert!(!ids.is_empty());
        let mut named = 0;
        for carrier in carriers() {
            match carrier {
                Carrier::Case(id) => {
                    assert!(ids.contains(*id), "{id} is no case of the Workload Profile");
                    named += 1;
                }
                // Each edge holds cases of the Workload Profile, which the
                // bound registry's own tests resolve one by one.
                Carrier::BoundEdges => {
                    for edge in [LimitEdge::Exact, LimitEdge::FirstOver] {
                        let held = REGISTRY.iter().flat_map(|entry| {
                            entry.registration.holdings().flat_map(move |holding| {
                                holding
                                    .edges()
                                    .into_iter()
                                    .filter(move |(at, _)| *at == edge)
                                    .filter_map(|(_, held)| match held {
                                        Edge::Held(cases) => Some(cases),
                                        Edge::Missing(_) => None,
                                    })
                                    .flatten()
                            })
                        });
                        let mut count = 0;
                        for id in held {
                            assert!(ids.contains(*id), "{id}");
                            count += 1;
                        }
                        assert!(count > 0, "{edge:?}");
                    }
                }
                Carrier::EveryCase | Carrier::State(..) => {}
            }
        }
        assert_eq!(named, 23);
    }

    /// Each state a dimension names is the one the dimension's name says.
    #[test]
    fn each_named_state_is_the_one_its_dimension_says() {
        let mut named = 0;
        for dimension in &DIMENSIONS {
            let Applicability::Applies(carriers) = dimension.applicability else {
                continue;
            };
            for carrier in carriers {
                if let Carrier::State(_, value) = carrier {
                    assert!(dimension.name.contains(value), "{dimension:?}");
                    named += 1;
                }
            }
        }
        assert_eq!(named, 5);
    }

    /// The Unicode-heavy input dimension names files that are mostly
    /// non-ASCII bytes.
    #[test]
    fn the_unicode_heavy_dimension_names_files_mostly_of_non_ascii_bytes() {
        let registry = Registry::load().expect("the Workload Profile is admitted");
        let dimension = DIMENSIONS
            .iter()
            .find(|dimension| dimension.name == "unicode-heavy-input")
            .unwrap();
        let Applicability::Applies(carriers) = dimension.applicability else {
            panic!("{dimension:?}");
        };
        for carrier in carriers {
            let Carrier::Case(id) = carrier else {
                panic!("{carrier:?}");
            };
            let case = registry
                .declarations()
                .find(|case| case.id() == *id)
                .unwrap();
            let source = case.fixture.source();
            let non_ascii = source.iter().filter(|byte| !byte.is_ascii()).count();
            assert!(non_ascii * 2 > source.len(), "{id}");
        }
    }

    #[test]
    fn each_named_state_is_one_the_profile_declares() {
        let registry = Registry::load().expect("the Workload Profile is admitted");
        let document = serde_json::to_value(AdmittedProfile::smoke(&registry).document()).unwrap();
        let declared: Vec<Execution> = document["operationStates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|declared| serde_json::from_value(declared["execution"].clone()).unwrap())
            .collect();
        assert!(!declared.is_empty());
        let mut named = 0;
        for carrier in carriers() {
            if let Carrier::State(field, value) = carrier {
                assert!(
                    declared
                        .iter()
                        .any(|execution| state(*field, execution) == *value),
                    "no declared state has {field:?} {value}"
                );
                named += 1;
            }
        }
        assert_eq!(named, 5);
    }
}
