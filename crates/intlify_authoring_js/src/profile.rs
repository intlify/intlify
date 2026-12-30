// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The authoring profile this Producer implements.
//!
//! A profile decides which host syntax counts as authoring: which imports are
//! intrinsics, which receivers are UI, which comments carry metadata. A context
//! pins one by identity and revision, and a Producer implementing a different
//! one refuses to run, rather than reading the source by its own rules while
//! the result carries the context's pin.
//!
//! The caller registers the module exports that are intrinsics, and admits
//! the DOM globals whose calls start a receiver. A profile with no intrinsic
//! recognizes no explicit form, and one that admits no DOM global recognizes
//! nothing automatically. Both are the right answer for a project that does
//! not use them, not a misconfiguration.
//!
//! Text recognized automatically carries a semantic usage from a closed
//! profile, so a context reading such a unit has to register that profile.
//! The usage names where the text is shown: `text-content` for the text of
//! an element, and the attribute's own name for the four attribute sinks.

use intlify_authoring::VersionedIdentity;

use crate::binding::{BindingError, Bindings, IntrinsicBinding};

/// Identity of the authoring profile this Producer implements.
pub const AUTHORING_PROFILE_IDENTITY: &str = "intlify-js-dom-authoring";

/// Revision of the authoring profile this Producer implements.
pub const AUTHORING_PROFILE_REVISION: &str = "0";

/// Identity of the usage profile automatic recognition assigns from.
pub const USAGE_PROFILE_IDENTITY: &str = "intlify-web-dom-usage";

/// Revision of the usage profile automatic recognition assigns from.
pub const USAGE_PROFILE_REVISION: &str = "0";

/// The usage of text assigned to a proven `textContent` or `innerText`
/// sink.
///
/// Explicit forms take no usage from where they are written, so a message's
/// revision never depends on whether the receiver around it could be proven.
pub const TEXT_CONTENT_USAGE: &str = "text-content";

/// The usages of text assigned to a proven attribute sink, each the name of
/// its attribute.
pub const ATTRIBUTE_USAGES: [&str; 4] = ["aria-label", "title", "placeholder", "alt"];

/// A property of a proven receiver whose text is shown, with the attribute
/// it reflects and the usage its text carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sink {
    /// The property assigned to, such as `ariaLabel`.
    pub(crate) property: &'static str,
    /// The attribute a `setAttribute` call names, or `None` for
    /// `textContent`, which reflects none.
    pub(crate) attribute: Option<&'static str>,
    /// The usage of the text.
    pub(crate) usage: &'static str,
}

/// Every sink of the profile. `innerText` shows text as `textContent` does,
/// so it carries the same usage.
pub(crate) const SINKS: [Sink; 6] = [
    Sink {
        property: "textContent",
        attribute: None,
        usage: TEXT_CONTENT_USAGE,
    },
    Sink {
        property: "innerText",
        attribute: None,
        usage: TEXT_CONTENT_USAGE,
    },
    Sink {
        property: "ariaLabel",
        attribute: Some(ATTRIBUTE_USAGES[0]),
        usage: ATTRIBUTE_USAGES[0],
    },
    Sink {
        property: "title",
        attribute: Some(ATTRIBUTE_USAGES[1]),
        usage: ATTRIBUTE_USAGES[1],
    },
    Sink {
        property: "placeholder",
        attribute: Some(ATTRIBUTE_USAGES[2]),
        usage: ATTRIBUTE_USAGES[2],
    },
    Sink {
        property: "alt",
        attribute: Some(ATTRIBUTE_USAGES[3]),
        usage: ATTRIBUTE_USAGES[3],
    },
];

/// The sink a property assigned to is, if it is one.
pub(crate) fn sink_property(name: &str) -> Option<Sink> {
    SINKS.into_iter().find(|sink| sink.property == name)
}

/// The sink an attribute a `setAttribute` call names is, if it is one. The
/// name is compared as written: another spelling of it is no sink.
pub(crate) fn sink_attribute(name: &str) -> Option<Sink> {
    SINKS.into_iter().find(|sink| sink.attribute == Some(name))
}

/// The `aria-` attributes besides `aria-label` whose value is text a reader
/// is told, each with the property that reflects it. Others hold a state
/// or name an element, such as `aria-expanded` and `aria-controls`.
const TOLD: [(&str, &str); 4] = [
    ("ariaDescription", "aria-description"),
    ("ariaPlaceholder", "aria-placeholder"),
    ("ariaRoleDescription", "aria-roledescription"),
    ("ariaValueText", "aria-valuetext"),
];

/// Whether what a property is assigned is shown as markup. Only elements and
/// shadow roots have these names.
pub(crate) fn markup_property(name: &str) -> bool {
    matches!(name, "innerHTML" | "outerHTML")
}

/// Whether a property assigned to shows text, though the profile localizes
/// none there: the text an element is replaced with, or an attribute a reader
/// is told. Only elements have these names.
pub(crate) fn shown_property(name: &str) -> bool {
    name == "outerText" || TOLD.iter().any(|(property, _)| *property == name)
}

/// Whether an attribute a `setAttribute` call names is one a reader is told,
/// though the profile localizes none there. As at a sink, the name is
/// compared as written.
pub(crate) fn shown_attribute(name: &str) -> bool {
    TOLD.iter().any(|(_, attribute)| *attribute == name)
}

/// A host global whose calls can start a proven DOM receiver.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DomGlobal {
    /// The standard `document`, whose `querySelector`, `getElementById` and
    /// `createElement` calls with one static string are the admitted
    /// receiver origins.
    Document,
}

/// The authoring profile one invocation reads source under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsAuthoringProfile {
    identity: VersionedIdentity,
    bindings: Bindings,
    dom: Box<[DomGlobal]>,
    asks: bool,
    silent: Box<[Box<str>]>,
}

impl JsAuthoringProfile {
    /// Return the profile this Producer implements, with no intrinsic
    /// registered.
    #[must_use]
    pub fn new() -> Self {
        Self {
            identity: VersionedIdentity::literal(
                AUTHORING_PROFILE_IDENTITY,
                AUTHORING_PROFILE_REVISION,
            ),
            bindings: Bindings::default(),
            dom: Box::default(),
            asks: false,
            silent: Box::default(),
        }
    }

    /// Register the module exports that are authoring intrinsics.
    ///
    /// The set replaces any registered before. A set that registers an empty
    /// module or export, one export twice, or one export as two intrinsics is
    /// refused, because a unit read under it would mean different things
    /// depending on which entry won.
    pub fn with_bindings(
        mut self,
        bindings: impl IntoIterator<Item = IntrinsicBinding>,
    ) -> Result<Self, BindingError> {
        self.bindings = Bindings::new(bindings)?;
        Ok(self)
    }

    /// Admit the DOM globals whose calls start a receiver.
    ///
    /// The set replaces any admitted before. A global is admitted only as
    /// itself: a local binding of the same name is still not it.
    #[must_use]
    pub fn with_dom_globals(mut self, globals: impl IntoIterator<Item = DomGlobal>) -> Self {
        let mut globals: Vec<DomGlobal> = globals.into_iter().collect();
        globals.sort_unstable();
        globals.dedup();
        self.dom = globals.into_boxed_slice();
        self
    }

    /// Ask about each string of a unit that nothing decides about, with a
    /// warning at it, or, as at first, about none.
    ///
    /// What the units declare is the same either way.
    #[must_use]
    pub const fn with_text_check(mut self, asks: bool) -> Self {
        self.asks = asks;
        self
    }

    /// Whether each string that nothing decides about is asked about.
    #[must_use]
    pub const fn asks(&self) -> bool {
        self.asks
    }

    /// Register the modules whose functions take no text a reader sees, such
    /// as one that takes a locale, so that no string given to one is asked
    /// about.
    ///
    /// The set replaces any registered before.
    #[must_use]
    pub fn with_silent_modules<'m>(mut self, modules: impl IntoIterator<Item = &'m str>) -> Self {
        self.silent = modules.into_iter().map(Box::from).collect();
        self
    }

    pub(crate) fn is_silent(&self, module: &str) -> bool {
        self.silent.iter().any(|silent| &**silent == module)
    }

    /// Whether an intrinsic is registered by the name `export`, of any module.
    /// One that is read from another module is so by mistake, and text is
    /// given to it all the same.
    pub(crate) fn names_intrinsic(&self, export: &str) -> bool {
        let mut bindings = self.bindings().iter();
        bindings.any(|binding| binding.export() == export)
    }

    /// Borrow the admitted DOM globals, in order.
    #[must_use]
    pub fn dom_globals(&self) -> &[DomGlobal] {
        &self.dom
    }

    /// Return the usage profile pin a context reading automatic recognition
    /// has to name.
    #[must_use]
    pub fn usage_profile() -> VersionedIdentity {
        VersionedIdentity::literal(USAGE_PROFILE_IDENTITY, USAGE_PROFILE_REVISION)
    }

    pub(crate) fn admits_document(&self) -> bool {
        self.dom.contains(&DomGlobal::Document)
    }

    /// Borrow the exact pin a context has to name.
    #[must_use]
    pub const fn identity(&self) -> &VersionedIdentity {
        &self.identity
    }

    /// Borrow the registered intrinsics, ordered by module and export.
    #[must_use]
    pub fn bindings(&self) -> &[IntrinsicBinding] {
        self.bindings.entries()
    }

    pub(crate) const fn binding_set(&self) -> &Bindings {
        &self.bindings
    }
}

impl Default for JsAuthoringProfile {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binding::Intrinsic;

    #[test]
    fn the_pin_is_the_exact_registered_pair() {
        let profile = JsAuthoringProfile::new();
        assert_eq!(
            profile.identity().identity().as_str(),
            "intlify-js-dom-authoring"
        );
        assert_eq!(profile.identity().revision().as_str(), "0");
        assert!(profile.bindings().is_empty());
    }

    #[test]
    fn registering_intrinsics_keeps_the_pin_and_refuses_a_contradiction() {
        let profile = JsAuthoringProfile::new()
            .with_bindings([IntrinsicBinding::new(
                "fixture-authoring",
                "intent",
                Intrinsic::Intent,
            )])
            .unwrap();
        assert_eq!(profile.identity(), JsAuthoringProfile::new().identity());
        assert_eq!(profile.bindings().len(), 1);
        assert_eq!(
            JsAuthoringProfile::new().with_bindings([
                IntrinsicBinding::new("fixture-authoring", "intent", Intrinsic::Intent),
                IntrinsicBinding::new("fixture-authoring", "intent", Intrinsic::NoIntent),
            ]),
            Err(BindingError::Conflict {
                module: "fixture-authoring".into(),
                export: "intent".into()
            })
        );
    }

    #[test]
    fn a_new_set_replaces_the_last_and_is_kept_in_order() {
        let profile = JsAuthoringProfile::default()
            .with_bindings([IntrinsicBinding::new(
                "fixture-authoring",
                "intent",
                Intrinsic::Intent,
            )])
            .unwrap()
            .with_bindings([
                IntrinsicBinding::new("fixture-authoring", "noIntent", Intrinsic::NoIntent),
                IntrinsicBinding::new("fixture-authoring", "mf2", Intrinsic::Mf2),
            ])
            .unwrap();
        let exports: Vec<&str> = profile
            .bindings()
            .iter()
            .map(IntrinsicBinding::export)
            .collect();
        assert_eq!(exports, ["mf2", "noIntent"]);
        // The recognizers read the same set the caller sees.
        assert_eq!(profile.binding_set().entries(), profile.bindings());
        assert_eq!(
            profile.binding_set().find("fixture-authoring", "intent"),
            None
        );
        assert_eq!(JsAuthoringProfile::default(), JsAuthoringProfile::new());
    }

    #[test]
    fn text_is_shown_at_a_sink_or_at_a_name_outside_the_profile_and_never_at_both() {
        for name in ["outerText", "ariaDescription"] {
            assert!(shown_property(name) && !markup_property(name), "{name}");
        }
        for name in ["innerHTML", "outerHTML"] {
            assert!(markup_property(name) && !shown_property(name), "{name}");
            assert_eq!(sink_property(name), None);
        }
        for (property, attribute) in TOLD {
            assert!(shown_property(property), "{property}");
            assert!(shown_attribute(attribute), "{attribute}");
            assert_eq!(sink_property(property), None);
            assert_eq!(sink_attribute(attribute), None);
        }
        for sink in SINKS {
            assert!(!shown_property(sink.property), "{}", sink.property);
            assert!(!markup_property(sink.property), "{}", sink.property);
            assert!(!sink.attribute.is_some_and(shown_attribute));
        }
        // A state, a reference, and another spelling show no text.
        for name in ["aria-expanded", "aria-controls", "Aria-Description"] {
            assert!(!shown_attribute(name), "{name}");
        }
        assert!(!shown_property("className"));
    }

    #[test]
    fn dom_globals_are_a_set_and_the_usage_pin_is_fixed() {
        let profile = JsAuthoringProfile::new();
        assert!(profile.dom_globals().is_empty());
        assert!(!profile.admits_document());
        let profile = profile.with_dom_globals([DomGlobal::Document, DomGlobal::Document]);
        assert_eq!(profile.dom_globals(), [DomGlobal::Document]);
        assert!(profile.admits_document());
        assert_eq!(profile.identity(), JsAuthoringProfile::new().identity());
        let usage = JsAuthoringProfile::usage_profile();
        assert_eq!(usage.identity().as_str(), "intlify-web-dom-usage");
        assert_eq!(usage.revision().as_str(), "0");
    }
}
