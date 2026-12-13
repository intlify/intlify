# intlify_authoring

Language-neutral authoring semantics for Intlify, a toolchain for compiling localization from application source.

> [!IMPORTANT]
>
> This crate implements Phase 1 of design 016. It assigns no persistent identity and reads no host language. A checked result is authoring evidence, not an identity-resolved authoring result. See [Current status](#current-status).

`intlify_authoring` holds the meaning that every host Producer shares: what a message _is_, what it requires of its use site, and when two messages are the same. A Producer for JavaScript, for Vue, or for any other host recognises its own syntax and then hands the decoded result here, so that the same source text does not acquire different semantics depending on which host found it.

## Role in Intlify

Three things have to agree across hosts, and all three live here.

**Displayed text and authored MF2 mean the same thing.** Ordinary UI text is encoded as an MF2 quoted pattern and then analysed by exactly the same parser and semantic pipeline as explicitly authored MF2. Braces in displayed text therefore never become interpolation merely because an application enabled localization.

**A message's requirements come from the message.** Which external parameters a use site must supply is read from the parsed message, not from a convention about how the call was written.

**Sameness is decided once.** Two messages have the same Intent revision when their projection is the same value. That projection, and the digest taken over it, decide when a translation stays valid and when it must be revisited, so they cannot be re-derived differently by each host.

## What a Producer supplies

A host Producer is responsible for everything language-specific, and supplies this crate with the result:

- the already decoded message text, as displayed text or as authored MF2;
- an `Occurrence` locating the declaration inside a `SourceSnapshot`;
- where that decoded text came from, as an `InputSegment` map, when the host decoded anything;
- the metadata values it recognised — source locale, surface class, description;
- the parameter names supplied at the use site, in the host's evaluation order, or nothing at all when a declaration has no use site yet;
- an `AuthoringContext` giving the checked inputs: the owner, the default source locale, the exact surface-class vocabulary, and a locale canonicalisation.

`resolve_declarations` then returns one `AuthoringResult` for the batch.

Two of those are worth stating as facts rather than as fields. Supplying an input map is what moves the returned extraction map into host coordinates; omitting it leaves the map in the coordinates of the supplied text, which is a different fact and not a missing one. The same map gives every record about a range inside the message, such as an MF2 syntax error, a `source_range()` in the unit, including the records of a declaration that was blocked and so has no extraction map to read. Supplying no parameters at all says the declaration has no use site in this batch, which is what a reusable declaration looks like before anything references it; supplying an empty list says a use site supplied nothing, and a message that requires a name then reports it missing.

## What this crate never does

These are guarantees, not current limitations:

- It retrieves no file, network, registry, or plugin, evaluates no host code, and holds no mutable global state.
- It never substitutes a requested locale, a host locale, `und`, or a language inferred from the text. A wrong source locale mistranslates silently instead of failing, so an absent basis blocks the declaration.
- It never invents a surface class from a file path, a component name, or a DOM tag. Membership in the vocabulary is exact.
- It never normalises literal content. The parser normalises a cooked literal so that matching works, but a revision has to carry the actual content, or two variant keys the parser matches identically would merge into one revision.
- It never evaluates or serialises a use-site expression. Only its position is retained.
- It never claims a byte-for-byte correspondence it was not given. Composing two maps slices only where a run asserts a positional correspondence, so an escape resolves to the character it escaped and never to the whole literal around it.

## Outcomes

One invocation produces one of three things, and they are deliberately not interchangeable:

| Outcome | Meaning | Reachable facts |
| --- | --- | --- |
| Checked | Every declaration in the scope resolved | `checked()` returns them all |
| Blocked | At least one declaration could not be resolved, including one that exhausted a bound on its own message | `checked()` returns `None`; `inspection_facts()` returns what was independently established |
| Operational failure | The invocation could not run — a bound on the invocation was exhausted, a provider could not answer, or a context input was invalid | `Err`, with no diagnostics to show an author |

A blocked result keeps its facts because they support inspection, and puts them behind a differently named accessor because they are not the complete authoring input a build requires. An operational failure is separated from a diagnostic because the author wrote nothing wrong and cannot fix it by editing source.

A bound is either on one declaration or on the invocation, and `AuthoringLimitKind::scope` says which. A bound on one message — its text or emitted size, its extraction segments, its parameter names, a metadata value, or its projection — blocks that declaration with an `authoring-resource-limit` record whose `limit()` names the bound, and the other declarations are still resolved. A bound on the invocation — how many declarations, vocabulary members or diagnostics it may hold — fails it. Either way no result is built from work that stopped short.

## Current status

This is an unpublished, workspace-internal crate.

Implemented:

- literal encoding with its complete extraction map, and the MF2 parser handoff, sharing one semantic pipeline;
- external parameter requirements, and their comparison with the use site;
- source-locale, surface-class, usage and description resolution against a checked context;
- design 017's semantic projection, its committed JSON Schema, and the Intent revision taken over it, with independent vectors re-hashed by a separate implementation;
- observational measurement of four operations, producing design 026's records through the shared implementation in `intlify_measurement`;
- design 017's `authoring-inventory`: the declared scope of one analysis, sealed under an integrity digest, with its committed JSON Schema, its admission, and independent vectors re-hashed by a separate implementation.

The fixture matrix in [`fixtures/phase1/README.md`](fixtures/phase1/README.md) maps each requirement to the test that pins it, and names the rows a later phase owns.

## What a host Producer uses

A host Producer reads its own syntax and hands the rest here. [`intlify_authoring_js`](../intlify_authoring_js/README.md) is the first, and these are the entry points it uses:

- `resolve_declarations(context, inputs, limits, workspace)` for a batch, or `resolve_declarations_with_cancellation` when the caller owns a probe;
- `AuthoringResult`'s accessors for facts and diagnostics;
- `compare_parameters` for a reference, whose declaration was analysed separately, reporting into the caller's own bounded collector;
- each `DeclarationInput`'s `input_map`, which carries the extraction map back through the host's own decoding;
- `SourceSnapshot::verify` to turn supplied bytes into evidence before addressing ranges in them;
- `AuthoringLimits` for the bounds, and `AnalysisWorkspace` for scratch reuse across declarations;
- `InventoryBuilder` to assemble what one analysis found into the representation a later phase consumes, and `InventoryArtifact::seal` to seal it.

## The inventory

An inventory records one analysis: the scope the caller declared, what happened to each unit in it, and the declarations, references and exclusions found. Three questions about it are kept apart, because they have different answers.

| Question | Answered by | Why it is separate |
| --- | --- | --- |
| Is the record well formed? | `AuthoringInventory::validate` | Order, duplicates, roles, owners and references can be checked without knowing anything else |
| Does it mean what it claims under this context? | `admit_inventory` | A projection is rebuilt from the retained MF2 and compared; locale, class and usage are checked against the context the caller supplies |
| Is it complete checked input a build may rely on? | `AuthoringInventory::is_complete_checked` | A complete scope in which a unit failed is a legitimate record of an attempt that did not succeed, not a malformed one |

Admission never trusts what an artifact says about itself. The digest is recomputed, the projection is recomputed, and supplied bytes are checked against each unit's snapshot before any range inside it is believed. A unit whose bytes were not supplied is admitted but named as unverified, because a range checked against real bytes is a stronger result than one checked for shape.

The envelope is shared with the other four kinds 017 registers. Each kind is its own type implementing `artifact::AuthoringArtifact`, which supplies sealing, integrity, references and comparison once, and `artifact::read_sealed` reads any of them in 017's order: bounded strict decoding, the exact kind tuple, the closed body, then the digest.

The ordinary entry admits nothing in this phase. It refuses the test context, which an ordinary build cannot construct, and it refuses the production kinds, which need checked 015 inputs and the 017/018 work later phases own. The test-owned entry is `test_context::admit_inventory`.

## What Phase 3 added

Phase 2 is complete. [`intlify_authoring_js`](../intlify_authoring_js/README.md) reads JavaScript and TypeScript units, recognises the explicit forms and bounded DOM text, reads `@intlify` metadata, and assembles the units into an inventory this crate admits. Its [fixture matrix](../intlify_authoring_js/fixtures/phase2/README.md) maps design 016's families to the tests on both sides.

Phase 3 added identity, and built on these without changing their shape:

- a complete checked inventory, one for which `is_complete_checked()` holds, and its `AuthoringArtifactReference` from `InventoryArtifact::reference`, which a registry update cites. `ArtifactRelation` tells the same artifact from a conflicting one under one reference;
- the declaration occurrence as the unit of identity. A reference names the occurrence it uses, equal text at two declarations is two occurrences, and no identifier is recorded;
- `completeness()` and each unit's `outcome()`, which decide whether an inventory may support a retirement. A partial scope, or one with a blocked or failed unit, never does.

What Phase 3 added is allocating a `MessageIntentId` from operating-system randomness on the host that publishes an update; the `intent-registry`, `intent-registry-update`, `message-intent` and `message-reference` codecs and their schemas; continuity verification against an exact base registry and the snapshots before and after; reconciliation plans; and checking a read-only compilation against the registry. Its pure core is complete: [`intlify_authoring_identity`](../intlify_authoring_identity/README.md) holds all of these and never generates a value itself, and [`intlify_local_host`](../intlify_local_host/README.md) draws values from operating-system randomness, publishes against in-memory state, and keeps that state in one [directory](../intlify_local_host/README.md#state-directory-and-edit-evidence) between processes. `intlify_workflow` keeps a project's registry there, under `.intlify/registry`. Publishing in production comes with a later plan.

Two questions remain open with designs 017 and 019. Whether scope membership is recorded where admission can check it: a unit removed from a sealed complete inventory is not detected today. And whether a host's binding configuration belongs in the basis: two configurations read the same source differently, and the basis records only the profile pin. Until they are answered, reconciliation takes the membership from the host and requires a complete inventory to match it, and a change of basis stops automatic newness and absence.

Production locale canonicalisation is design 015's Phase 2; the provider trait duplicated here is unified at that integration.
