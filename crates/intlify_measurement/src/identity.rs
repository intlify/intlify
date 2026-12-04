// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The instance-identity domains design 026 registers, over 017's primitives.
//!
//! Token, 256-bit value, digest, and versioned-identity spellings belong to
//! `intlify_shared_json`. The two common instance domains, the Measurement Case
//! presentation, and the governing specification are 026 decisions and stay
//! here. Every other instance domain belongs to the owner that registers it,
//! so this module admits an owner domain as a checked token rather than
//! enumerating one owner's spellings for every other owner to carry.
//!
//! An instance ID is neither a semantic checksum nor an assertion about a
//! trusted runner.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use intlify_shared_json::token::hex;
pub use intlify_shared_json::token::{
    valid_hex256, valid_identity, Hex256, IdentityFailure, IntegrityDigest, Token,
    VersionedIdentity,
};

/// The 026 specification that governs every common record.
#[must_use]
pub fn specification() -> VersionedIdentity {
    VersionedIdentity::literal("intlify-design-026", "0")
}

const COMMON_RECORD: &str = "intlify-verification-record-v0";
const COMMON_RUN: &str = "intlify-measurement-run-v0";

fn valid_case(value: &str) -> bool {
    value.strip_prefix("mc0_").is_some_and(valid_hex256)
}

intlify_shared_json::shared_string_type!(
    pub CaseIdentity,
    valid_case,
    "^mc0_[0-9a-f]{64}$",
    "invalid Measurement Case identity"
);

impl CaseIdentity {
    /// Present one complete case digest in its registered spelling.
    #[must_use]
    pub fn from_hash(bytes: [u8; 32]) -> Self {
        Self::from_validated(&format!("mc0_{}", hex(bytes))).expect("rendered case identity")
    }
}

fn valid_label(value: &str) -> bool {
    let bytes = value.as_bytes();
    let boundary = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    !bytes.is_empty()
        && boundary(bytes[0])
        && boundary(bytes[bytes.len() - 1])
        && bytes
            .iter()
            .all(|byte| boundary(*byte) || matches!(byte, b'.' | b'_' | b'-' | b'/'))
}

// An owner spells a versioned codec, framing, or digest domain with a `/`, so
// these are not IdentityTokens. This crate retains the owner's exact spelling
// and never normalizes it into the token grammar.
intlify_shared_json::shared_string_type!(
    pub OwnerLabel,
    valid_label,
    "^[a-z0-9](?:[a-z0-9._/-]*[a-z0-9])?$",
    "invalid owner label"
);

impl OwnerLabel {
    /// Retain one label the owner registers as a literal.
    ///
    /// # Panics
    ///
    /// Panics when the literal is outside the label grammar. A registered label
    /// is an implementation constant, so an invalid one is a defect.
    #[must_use]
    pub fn literal(value: &'static str) -> Self {
        Self::from_validated(value).expect("registered owner label")
    }
}

intlify_shared_json::shared_string_type!(
    pub NativeChecksum,
    valid_hex256,
    "^[0-9a-f]{64}$",
    "invalid native observation checksum"
);

impl NativeChecksum {
    /// Present an owner's complete 256-bit checksum.
    ///
    /// The algorithm and framing belong to the owner and are recorded beside
    /// this value. This type carries the result, and never implies that two
    /// equal values were produced under the same framing.
    #[must_use]
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self::from_validated(&hex(bytes)).expect("rendered native checksum")
    }
}

/// The two instance domains 026 itself registers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum CommonDomain {
    #[serde(rename = "intlify-verification-record-v0")]
    Record,
    #[serde(rename = "intlify-measurement-run-v0")]
    Run,
}

impl CommonDomain {
    /// Return the exact registered spelling.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Record => COMMON_RECORD,
            Self::Run => COMMON_RUN,
        }
    }
}

// Ordering follows the registered spelling, not declaration order, so that the
// order of two domains does not change when another one is registered.
impl Ord for CommonDomain {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.name().as_bytes().cmp(other.name().as_bytes())
    }
}
impl PartialOrd for CommonDomain {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

fn valid_owner_domain(value: &str) -> bool {
    // An owner cannot register either common domain: those two are produced by
    // this crate, and a record naming one of them must decode as the common
    // identity rather than as an owner's look-alike.
    valid_identity(value) && value != COMMON_RECORD && value != COMMON_RUN
}

/// One instance domain an owner registers.
///
/// This is written out rather than produced by the shared string macro because
/// its schema must exclude the two common spellings as well as match the token
/// grammar. A lookahead pattern would not do: it is outside the regular subset
/// an admitting implementation can be relied on to compile. An exclusion is a
/// schema constraint every Draft 7 validator supports, so the generated schema
/// admits exactly what the decoder below admits.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct OwnerDomain(String);

impl<'de> Deserialize<'de> for OwnerDomain {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        if valid_owner_domain(&value) {
            Ok(Self(value))
        } else {
            Err(serde::de::Error::custom("invalid owner instance domain"))
        }
    }
}

impl schemars::JsonSchema for OwnerDomain {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "OwnerDomain".into()
    }
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "pattern": intlify_shared_json::token::ID_PATTERN,
            "not": {"enum": [COMMON_RECORD, COMMON_RUN]}
        })
    }
}

impl OwnerDomain {
    /// Retain one already validated spelling.
    pub fn from_validated(value: &str) -> Result<Self, IdentityFailure> {
        valid_owner_domain(value)
            .then(|| Self(value.to_owned()))
            .ok_or(IdentityFailure::InvalidToken)
    }

    /// Borrow the exact retained spelling.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One fresh instance identity in a domain this crate registers.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RecordIdentity {
    domain: CommonDomain,
    value: Hex256,
}

/// One fresh instance identity in a domain an owner registers.
///
/// The domain is the owner's, so this crate checks its grammar and its
/// separation from the common domains, never its meaning.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OwnerRecordIdentity {
    domain: OwnerDomain,
    value: Hex256,
}

/// Either instance identity, as a reference target carries them equally.
///
/// The two are still separate types: a common record's own identity is never
/// an owner instance, and reading one out of a reference does not make it one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum AnyIdentity {
    Common(RecordIdentity),
    Owner(OwnerRecordIdentity),
}

impl AnyIdentity {
    /// Borrow this target when it is a common record identity.
    ///
    /// Absence is meaningful: an owner instance is never resolvable as a
    /// common record merely because a reference can name either one.
    #[must_use]
    pub const fn as_common(&self) -> Option<&RecordIdentity> {
        match self {
            Self::Common(identity) => Some(identity),
            Self::Owner(_) => None,
        }
    }

    /// Borrow this target when it is an owner instance identity.
    #[must_use]
    pub const fn as_owner(&self) -> Option<&OwnerRecordIdentity> {
        match self {
            Self::Owner(identity) => Some(identity),
            Self::Common(_) => None,
        }
    }

    fn parts(&self) -> (&str, &Hex256) {
        match self {
            Self::Common(identity) => (identity.domain.name(), &identity.value),
            Self::Owner(identity) => (identity.domain.as_str(), &identity.value),
        }
    }
}

// Ordering is over the wire spelling, so two identities compare the same way
// whether they were issued by this crate or by an owner. Enum position would
// instead sort every common identity before every owner one.
impl Ord for AnyIdentity {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        let (domain, value) = self.parts();
        let (other_domain, other_value) = other.parts();
        domain
            .as_bytes()
            .cmp(other_domain.as_bytes())
            .then_with(|| value.cmp(other_value))
    }
}
impl PartialOrd for AnyIdentity {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Where the value of each new instance identity is drawn from.
///
/// Every ordinary producer draws from [`Entropy`]. A test can hand a producer
/// another source that replaces each value with a fixed one, so that the run
/// it drives produces the same records every time. A source supplies only the
/// value: the domain an identity is issued in is still the producer's choice.
pub trait InstanceSource {
    /// Draw the 32 bytes of one new value.
    fn draw(&mut self) -> Result<[u8; 32], IdentityFailure>;
}

/// The operating system's cryptographic randomness.
///
/// Nothing derives a value from a timestamp, a process identifier, a host
/// name, or anything a caller supplied: an instance identity drawn here must
/// not be predictable or reconstructible from the record it appears in.
/// Entropy can still be unavailable, and that is a failure rather than a
/// weaker value.
#[derive(Debug, Clone, Copy)]
pub struct Entropy;

impl InstanceSource for Entropy {
    fn draw(&mut self) -> Result<[u8; 32], IdentityFailure> {
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes).map_err(|_| IdentityFailure::EntropyUnavailable)?;
        Ok(bytes)
    }
}

impl RecordIdentity {
    /// Issue one fresh identity in a common domain.
    pub fn fresh(domain: CommonDomain) -> Result<Self, IdentityFailure> {
        Self::fresh_from(domain, &mut Entropy)
    }

    /// Issue one identity in a common domain, with its value drawn from
    /// `source`.
    pub fn fresh_from(
        domain: CommonDomain,
        source: &mut dyn InstanceSource,
    ) -> Result<Self, IdentityFailure> {
        Ok(Self {
            domain,
            value: Hex256::from_hash(source.draw()?),
        })
    }

    /// Return the registered domain this identity was issued in.
    #[must_use]
    pub const fn domain(&self) -> CommonDomain {
        self.domain
    }
}

impl OwnerRecordIdentity {
    /// Issue one fresh identity in a domain the owner registers.
    pub fn fresh(domain: &str) -> Result<Self, IdentityFailure> {
        Self::fresh_from(domain, &mut Entropy)
    }

    /// Issue one identity in a domain the owner registers, with its value
    /// drawn from `source`. A domain the owner cannot register draws nothing.
    pub fn fresh_from(
        domain: &str,
        source: &mut dyn InstanceSource,
    ) -> Result<Self, IdentityFailure> {
        Ok(Self {
            domain: OwnerDomain::from_validated(domain)?,
            value: Hex256::from_hash(source.draw()?),
        })
    }

    /// Borrow the registered domain this identity was issued in.
    #[must_use]
    pub fn domain(&self) -> &str {
        self.domain.as_str()
    }
}

impl From<&RecordIdentity> for AnyIdentity {
    fn from(value: &RecordIdentity) -> Self {
        Self::Common(value.clone())
    }
}

impl From<&OwnerRecordIdentity> for AnyIdentity {
    fn from(value: &OwnerRecordIdentity) -> Self {
        Self::Owner(value.clone())
    }
}

/// A source whose `n`th value repeats `n` in each of its 32 bytes, and which
/// is unavailable once it has drawn as many values as it was given.
#[cfg(test)]
pub(crate) struct Sequence {
    drawn: u8,
    available: u8,
}

#[cfg(test)]
impl Sequence {
    pub(crate) const fn new(available: u8) -> Self {
        Self {
            drawn: 0,
            available,
        }
    }
}

#[cfg(test)]
impl InstanceSource for Sequence {
    fn draw(&mut self) -> Result<[u8; 32], IdentityFailure> {
        if self.drawn == self.available {
            return Err(IdentityFailure::EntropyUnavailable);
        }
        self.drawn += 1;
        Ok([self.drawn; 32])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn case_identity_is_closed_and_distinct_from_a_shared_digest() {
        let case = CaseIdentity::from_hash([0xab; 32]);
        assert_eq!(
            serde_json::to_value(&case).unwrap(),
            json!(format!("mc0_{}", "ab".repeat(32)))
        );
        let digest = IntegrityDigest::from_hash([0xab; 32]);
        assert!(
            serde_json::from_value::<CaseIdentity>(serde_json::to_value(digest).unwrap()).is_err()
        );
        for text in [
            "ab".repeat(32),
            format!("mc0_{}", "AB".repeat(32)),
            format!("mc0_{}", "a".repeat(63)),
            format!("mc0_{}", "g".repeat(64)),
        ] {
            assert!(serde_json::from_value::<CaseIdentity>(json!(text)).is_err());
        }
        for value in [json!(0), json!(null), json!({}), json!([])] {
            assert!(serde_json::from_value::<CaseIdentity>(value).is_err());
        }
    }

    #[test]
    fn an_owner_label_keeps_a_versioned_codec_spelling_that_a_token_would_reject() {
        for label in [
            "intlify-config-owner-run-result/0",
            "intlify-config-minimum-observation/0",
            "blake3-256",
            "owner-run-result",
        ] {
            assert_eq!(OwnerLabel::literal(label).as_str(), label);
        }
        // A label is still closed: it is not free text that happens to contain
        // a slash. Only the boundaries and the character set are constrained.
        for invalid in ["", "/leading", "trailing/", "Upper/0", "has space", "a b"] {
            assert_eq!(
                OwnerLabel::from_validated(invalid),
                Err(IdentityFailure::InvalidToken),
                "{invalid} was admitted as an owner label"
            );
        }
        // The token grammar would reject the very spelling owners register, so
        // the two types are not interchangeable in either direction.
        assert!(Token::new("intlify-config-owner-run-result/0").is_err());
    }

    #[test]
    fn the_governing_specification_is_the_exact_registered_pair() {
        assert_eq!(
            serde_json::to_value(specification()).unwrap(),
            json!({"identity": "intlify-design-026", "revision": "0"})
        );
    }

    #[test]
    fn identity_domains_and_complete_pairs_are_not_interchangeable() {
        let original = json!({"domain": "intlify-verification-record-v0", "value": "0".repeat(64)});
        let first: RecordIdentity = serde_json::from_value(original.clone()).unwrap();
        let mut changed = original.clone();
        changed["domain"] = json!("intlify-measurement-run-v0");
        assert_ne!(
            first,
            serde_json::from_value::<RecordIdentity>(changed).unwrap()
        );
        for action in 0..4 {
            let mut invalid = original.clone();
            match action {
                0 => invalid["domain"] = json!("unknown-domain"),
                1 => invalid["value"] = json!("0".repeat(63)),
                2 => {
                    invalid.as_object_mut().unwrap().remove("domain");
                }
                _ => invalid["extra"] = json!(true),
            }
            assert!(serde_json::from_value::<RecordIdentity>(invalid).is_err());
        }
    }

    #[test]
    fn an_owner_domain_is_checked_but_can_never_be_a_common_one() {
        let owner = json!({"domain": "intlify-config-owner-result-v0", "value": "0".repeat(64)});
        let decoded: OwnerRecordIdentity = serde_json::from_value(owner.clone()).unwrap();
        assert_eq!(decoded.domain(), "intlify-config-owner-result-v0");
        for domain in [
            "intlify-verification-record-v0",
            "intlify-measurement-run-v0",
            "Owner-Domain",
            "",
            "-leading",
        ] {
            let mut invalid = owner.clone();
            invalid["domain"] = json!(domain);
            assert!(
                serde_json::from_value::<OwnerRecordIdentity>(invalid).is_err(),
                "{domain} was admitted as an owner instance domain"
            );
        }
    }

    #[test]
    fn a_reference_target_keeps_the_two_identity_kinds_apart() {
        let common = json!({"domain": "intlify-verification-record-v0", "value": "0".repeat(64)});
        let owner = json!({"domain": "intlify-config-owner-result-v0", "value": "0".repeat(64)});
        // A common domain resolves to the common identity, never to an owner
        // look-alike whose domain merely satisfies the token grammar.
        assert!(matches!(
            serde_json::from_value::<AnyIdentity>(common.clone()).unwrap(),
            AnyIdentity::Common(_)
        ));
        assert!(matches!(
            serde_json::from_value::<AnyIdentity>(owner.clone()).unwrap(),
            AnyIdentity::Owner(_)
        ));
        // Both keep their exact wire form, so a reference is unchanged by the
        // kind its target happens to have.
        for value in [common, owner] {
            assert_eq!(
                serde_json::to_value(serde_json::from_value::<AnyIdentity>(value.clone()).unwrap())
                    .unwrap(),
                value
            );
        }
        let mut unknown = json!({"domain": "intlify-measurement-run-v0", "value": "0".repeat(64)});
        unknown["extra"] = json!(true);
        assert!(serde_json::from_value::<AnyIdentity>(unknown).is_err());
    }

    #[test]
    fn the_generated_schema_admits_exactly_what_the_decoder_admits() {
        // A document that validates and then fails to decode is a schema that
        // describes a different type than the one it was generated from.
        let schema = crate::schema::draft7_schema::<OwnerRecordIdentity>().unwrap();
        let validator = jsonschema::draft7::new(&schema).unwrap();
        for (domain, admitted) in [
            ("intlify-config-owner-result-v0", true),
            ("intlify-authoring-owner-result-v0", true),
            ("intlify-verification-record-v0", false),
            ("intlify-measurement-run-v0", false),
            ("Owner-Domain", false),
            ("-leading", false),
        ] {
            let value = json!({"domain": domain, "value": "0".repeat(64)});
            assert_eq!(validator.is_valid(&value), admitted, "schema: {domain}");
            assert_eq!(
                serde_json::from_value::<OwnerRecordIdentity>(value).is_ok(),
                admitted,
                "decoder: {domain}"
            );
        }
    }

    #[test]
    fn a_fresh_identity_is_unique_and_stays_in_its_requested_domain() {
        let first = RecordIdentity::fresh(CommonDomain::Record).unwrap();
        let second = RecordIdentity::fresh(CommonDomain::Record).unwrap();
        assert_ne!(first, second);
        assert_eq!(first.domain(), CommonDomain::Record);
        assert_eq!(
            RecordIdentity::fresh(CommonDomain::Run).unwrap().domain(),
            CommonDomain::Run
        );
        let owner = OwnerRecordIdentity::fresh("intlify-config-owner-result-v0").unwrap();
        assert_ne!(
            owner,
            OwnerRecordIdentity::fresh("intlify-config-owner-result-v0").unwrap()
        );
        assert_eq!(
            OwnerRecordIdentity::fresh("intlify-verification-record-v0"),
            Err(IdentityFailure::InvalidToken)
        );
    }

    #[test]
    fn a_source_supplies_only_the_value_of_an_identity_in_the_domain_its_producer_selects() {
        let mut source = Sequence::new(3);
        let record = RecordIdentity::fresh_from(CommonDomain::Record, &mut source).unwrap();
        let run = RecordIdentity::fresh_from(CommonDomain::Run, &mut source).unwrap();
        let owner =
            OwnerRecordIdentity::fresh_from("intlify-config-owner-result-v0", &mut source).unwrap();
        for (issued, expected) in [
            (
                serde_json::to_value(record).unwrap(),
                json!({"domain": "intlify-verification-record-v0", "value": "01".repeat(32)}),
            ),
            (
                serde_json::to_value(run).unwrap(),
                json!({"domain": "intlify-measurement-run-v0", "value": "02".repeat(32)}),
            ),
            (
                serde_json::to_value(owner).unwrap(),
                json!({"domain": "intlify-config-owner-result-v0", "value": "03".repeat(32)}),
            ),
        ] {
            assert_eq!(issued, expected);
        }
        // A domain the owner cannot register is refused before anything is
        // drawn, so the source's exhaustion is not what refuses it. A source
        // that has nothing left issues nothing rather than a repeated value.
        assert_eq!(
            OwnerRecordIdentity::fresh_from("intlify-verification-record-v0", &mut source),
            Err(IdentityFailure::InvalidToken)
        );
        assert_eq!(
            RecordIdentity::fresh_from(CommonDomain::Record, &mut source),
            Err(IdentityFailure::EntropyUnavailable)
        );
        assert_eq!(
            OwnerRecordIdentity::fresh_from("intlify-config-owner-result-v0", &mut source),
            Err(IdentityFailure::EntropyUnavailable)
        );
        // The operating system's source draws a new value every time.
        assert_ne!(Entropy.draw().unwrap(), Entropy.draw().unwrap());
    }
}
