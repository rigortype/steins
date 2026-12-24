# Architecture Decision Records

This directory holds the Architecture Decision Records for Steins. Each one
captures a decision that constrains the design, the forcing reason behind it,
and the consequences accepted in exchange. An ADR is the record of *intent*:
where an ADR and the [type specification](../type-specification/README.md)
disagree about what the analyzer does **today**, the specification binds; where
they disagree about what it **should** do, the ADR binds.

## How to read

Four ADRs carry most of the weight — read these first and the rest fall into
place:

- **[ADR-0001](0001-call-site-value-propagation.md)** — call-site value
  propagation, the core analysis model every other decision follows from.
- **[ADR-0002](0002-two-layer-diagnostics-zero-fp.md)** — the zero-FP proof
  layer, named policy profiles, and the refusal of numeric levels.
- **[ADR-0004](0004-php-sidecar-default-on.md)** — the PHP sidecar: ask the
  project's own runtime, degrade to a sound subset when it is absent.
- **[ADR-0035](0035-four-layer-value-domain.md)** — the four-layer value
  domain the whole type system is expressed in.

From there, three clusters:

- **Type semantics** — 0029–0033, 0035–0037, 0042–0045, 0052, 0056, 0097, 0098.
- **Effects and throws** — 0005–0008, 0018, 0019, 0040, 0055, 0067, 0068,
  0082, 0099.
- **Apparatus and surfaces** — 0013, 0020–0026, 0049, 0050, 0053, 0054, 0059,
  0095.

Steins ADRs carry no `Status:` field. An ADR is in this directory because it was
accepted; where implementation is still in flight, the ADR says so inline and
[not-implemented.md](../type-specification/not-implemented.md) collects the gap
list in one place.

## Index

| # | Title |
| --- | --- |
| ADR-0001 | [Call-site value propagation as the core analysis model](0001-call-site-value-propagation.md) |
| ADR-0002 | [Two-layer diagnostics: zero-FP proof layer, named policy profiles, no numeric levels](0002-two-layer-diagnostics-zero-fp.md) |
| ADR-0003 | [Syntax tree contract owned by Steins; Mago's parser evaluated behind it](0003-syntax-tree-ownership.md) |
| ADR-0004 | [PHP sidecar: default-on, runs the project's own PHP, degrades to a sound subset](0004-php-sidecar-default-on.md) |
| ADR-0005 | [Effects: a second inferred dimension, declarations as envelopes, closed origins](0005-effects-second-inferred-dimension.md) |
| ADR-0006 | [Effect envelopes are spelled as native attributes; @throws stays Throwable-only](0006-effect-declaration-syntax.md) |
| ADR-0007 | [Throw-envelope accounting: Error + LogicException unchecked, the rest checked](0007-checked-unchecked-throw-accounting.md) |
| ADR-0008 | [Initial effect labels](0008-initial-effect-lattice.md) |
| ADR-0009 | [Demand-driven incremental engine (salsa-style) from the start](0009-salsa-demand-driven-engine.md) |
| ADR-0010 | [Own codemod engine + fix-its; no Rector integration; agent-first surface](0010-own-codemod-engine-agent-first.md) |
| ADR-0011 | [Scope floor: PHP 8.x only, 8.1 as the working floor](0011-php-floor-8x-only.md) |
| ADR-0012 | [Rigor's plugin architecture imported; framework support deferred, Laravel eventually first-class](0012-plugin-architecture-frameworks-deferred.md) |
| ADR-0013 | [Verification apparatus: FP-gate corpus, counterexample constructibility, differential as instrument](0013-verification-apparatus.md) |
| ADR-0014 | [Builtin catalog: php-src stubs as base, Steins effect layer on top, phpstorm-stubs as PECL supplement](0014-builtin-catalog-sourcing.md) |
| ADR-0015 | [Inference descends into vendor/, per-package budgets, vendor diagnostics off](0015-vendor-propagation-with-budgets.md) |
| ADR-0016 | [Why a new design rather than evolving an existing checker](0016-greenfield-not-upstream.md) |
| ADR-0017 | [Lint and format are not Steins' business: separate-process backends, never linked](0017-no-lint-no-format.md) |
| ADR-0018 | [Hierarchical effect labels: dot-path strings, prefix subsumption, open registry](0018-hierarchical-effect-labels.md) |
| ADR-0019 | [never, exit, and control effects: the type/effect division of labor](0019-never-exit-and-control-effects.md) |
| ADR-0020 | [CLI surface: six commands, two deliberate absences](0020-cli-surface.md) |
| ADR-0021 | [Catalog seeding is demand-driven; the initial FP-gate corpus](0021-catalog-seeding-and-corpus.md) |
| ADR-0022 | [Diagnostic IDs: emitter-decoupled family.rule registry; JSONL baseline](0022-diagnostic-id-registry-and-baseline.md) |
| ADR-0023 | [Config: steins.toml carries intent; suppression splits into three channels](0023-config-toml-and-suppression-channels.md) |
| ADR-0024 | [Sidecar protocol: JSON-RPC over stdio, single-file runner, four core methods](0024-sidecar-protocol.md) |
| ADR-0025 | [License boundaries: MIT vocabulary, Apache-2.0 core (G3 settled)](0025-license-boundaries-and-packaging.md) |
| ADR-0026 | [Corpus harness as xtask: pinned lock, red-on-any-finding gate](0026-corpus-harness-xtask.md) |
| ADR-0027 | [Propagation is staged through a linear trace IR; unknown lowers to Barrier](0027-linear-trace-ir-staged-propagation.md) |
| ADR-0028 | [Folding runs outside the salsa query graph (for now)](0028-folding-outside-query-graph.md) |
| ADR-0029 | [PHPDoc type grammar: phpstan/phpdoc-parser compatibility, own Rust implementation](0029-phpdoc-grammar-phpstan-compat.md) |
| ADR-0030 | [Type-operation semantics: PHPStan's denotational core + a divergence registry](0030-type-semantics-phpstan-core-divergence-registry.md) |
| ADR-0031 | [Branch-sensitive analysis: structured trace tree, trinary conditions, staged](0031-structured-trace-tree-branch-analysis.md) |
| ADR-0032 | [Generics under call-site propagation: no solver where values flow](0032-generics-under-propagation.md) |
| ADR-0033 | [Closures as values, invocation-shape catalog, and Liskov as a standing rule](0033-closures-as-values-and-liskov.md) |
| ADR-0034 | [Transform engine: EditPlan transactions, code preconditions, dual verification](0034-transform-engine-skeleton.md) |
| ADR-0035 | [The four-layer value domain: refinements as predicate sets, not accessory types](0035-four-layer-value-domain.md) |
| ADR-0036 | [Object state: store-based heap, escape sets, readonly immunity](0036-object-state-heap-model.md) |
| ADR-0037 | [Trust stratification: a proven value never loses to a declared type](0037-trust-stratification-proven-beats-declared.md) |
| ADR-0038 | [No taint analysis; value provenance labels reserved as the general mechanism](0038-no-taint-value-provenance-labels-reserved.md) |
| ADR-0039 | [Plugin contract: composer-distributed declaration suppliers with pattern subscriptions](0039-plugin-contract.md) |
| ADR-0040 | [Throw damming: the one effect that dies, and how it dies](0040-throw-damming-semantics.md) |
| ADR-0041 | [phpdoc→native promotion v1: scope, refusal taxonomy, honesty-repair sibling](0041-phpdoc-native-promotion-v1-scope.md) |
| ADR-0042 | [Failure-cause labels on union arms: the benevolent-union replacement](0042-failure-arm-labels-no-benevolent.md) |
| ADR-0043 | [Object/method world: native object acceptance over a trinary is-a oracle](0043-object-method-world.md) |
| ADR-0044 | [Data-mapper support: dependent shapes, witness refs, mapper returns as runtime truth](0044-data-mapper-packs-dependent-shapes.md) |
| ADR-0045 | [PSR knowledge: vendor recovers the types, the engine supplies the semantics](0045-psr-knowledge-synthetic-envelopes.md) |
| ADR-0046 | [Dynamism posture: eval, dynamic include, unserialize — unanalyzability, not nondeterminism](0046-dynamism-unanalyzability-posture.md) |
| ADR-0047 | [Per-service project partitioning: scoped enumeration obstacles for transforms](0047-project-partitioning.md) |
| ADR-0048 | [Position queries: replay over retention](0048-position-query-architecture.md) |
| ADR-0049 | [Finding breadth: undefined symbols, arity, offset access as absence proofs](0049-finding-breadth-family.md) |
| ADR-0050 | [Diagnostic layers and profiles: registry-carried layers, proof-only default, named surfaces](0050-diagnostic-layers-profiles.md) |
| ADR-0051 | [Template scope transfer: templates as functions, render sites as call sites](0051-template-scope-transfer.md) |
| ADR-0052 | [Narrowing and subtraction: stratified guard facts, arm-wise subtraction, the extracted normalizer](0052-narrowing-and-subtraction.md) |
| ADR-0053 | [The dump surface: a debug lane for requested introspection — dumpType family port, var_dump default-on](0053-dump-surface.md) |
| ADR-0054 | [CI surface: four renderings of one surface, and the doctor posture report](0054-ci-surface.md) |
| ADR-0055 | [Class-level purity defaults, the `Impure` top envelope, and the mutation label family](0055-class-purity-impure-top-mutation-effects.md) |
| ADR-0056 | [Builtin return facts: reflected envelope, curated refinement within it](0056-builtin-return-facts.md) |
| ADR-0057 | [Returned-allocation heap transfer: return-object summaries, rebound by copy](0057-returned-allocation-heap-transfer.md) |
| ADR-0058 | [Runtime-enforced invariant promotion: enforcement outranks annotation](0058-runtime-invariant-promotion.md) |
| ADR-0059 | [Lean 4 as the value domain's specification: proofs over the algebra, differential vectors over the implementation](0059-lean-spec-for-value-domain.md) |
| ADR-0060 | [The Packagist vendor is `typedduck`, not the namespace and not the GitHub org](0060-packagist-vendor-name.md) |
| ADR-0061 | [Argument-dependent builtin returns: the type rung, its envelope gate, and the PHPStan port terms](0061-argument-dependent-builtin-returns.md) |
| ADR-0062 | [Array semantics: the ConstantArrayType import, split across order-witnessed values and order-declared shapes](0062-array-semantics-two-lane-constant-arrays.md) |
| ADR-0063 | [Pure-function typing: semantic effect propagation first, conditional-purity contracts second](0063-pure-function-typing-conditional-purity.md) |
| ADR-0064 | [Dynamic return typing: the PHPStan extension-point import lands in five named seams](0064-dynamic-return-import-taxonomy.md) |
| ADR-0065 | [Browser playground: the analysis core as a static wasm asset, no backend](0065-browser-playground-wasm.md) |
| ADR-0066 | [The fold surface reaches the browser by request replay, over a transport the policy does not know](0066-replay-fold-transport.md) |
| ADR-0067 | [Proven and declared are two effect lanes; an envelope can be a source only in the second](0067-proven-declared-effect-lanes.md) |
| ADR-0068 | [Plugin effect facts live in the declared lane; label roots follow the vendor name](0068-plugin-effect-facts-declared-lane-label-ownership.md) |
| ADR-0069 | [A builtin's declared return type gets an Asserted floor, imported by name and firewalled by grade](0069-asserted-static-envelope-floor.md) |
| ADR-0070 | [A fact survives a call that takes its variable by value](0070-by-value-call-argument-survival.md) |
| ADR-0071 | [The acceptance relation learns the array vocabulary](0071-array-vocabulary-subsumption.md) |
| ADR-0072 | [The acceptance relation's third face: a shape fact judged against a contract](0072-shape-fact-acceptance.md) |
| ADR-0073 | [A statement-level inline `@var` is a cast: it re-seeds the lane a `@param` would have seeded](0073-inline-var-cast-seeding.md) |
| ADR-0074 | [A `@psalm-trace` docblock asks the dump surface's question](0074-trace-annotation.md) |
| ADR-0075 | [A method call's summary rebinds where a function's does](0075-method-call-summary-rebinding.md) |
| ADR-0076 | [Loop-to-array_map: the first effect-preconditioned transform](0076-loop-to-array-map-transform.md) |
| ADR-0077 | [A by-reference out-parameter carries a fact only where the call proves it was written](0077-out-parameter-fact-seeding.md) |
| ADR-0078 | [Member-kind diagnostic families and the port-wave floor table](0078-member-kind-diagnostic-families.md) |
| ADR-0079 | [A file that fails to parse is named loudly and dams the absence family](0079-parse-failure-dam.md) |
| ADR-0080 | [A PHP string value carries bytes, not a lossy UTF-8 decoding](0080-php-strings-are-byte-strings.md) |
| ADR-0081 | [Binding presence: a lowering-side reachability pass for the maybe-undefined pair](0081-binding-presence-reachability.md) |
| ADR-0082 | [Interop envelopes: parameterized purity tags as the unchecked docblock spelling of effect envelopes](0082-interop-envelopes.md) |
| ADR-0083 | [Output is an ambient channel under `io`, split by ob_start-capturability](0083-io-output-ambient-channel.md) |
| ADR-0084 | [Tolerated effects: policy-declared discharge at judgment time](0084-tolerated-effects.md) |
| ADR-0085 | [The abstract union layer: a Fact may span bases](0085-abstract-union-layer.md) |
| ADR-0086 | [Call-site heap entry: an argument's object crosses the binding descent by copy](0086-call-site-heap-entry.md) |
| ADR-0087 | [The `unset` pseudo-type: a phpdoc union member that says the variable may not be there](0087-unset-pseudo-type.md) |
| ADR-0088 | [`match` exhaustiveness: two coverage grades, the defensive terminator, and the sentinel parameter](0088-match-exhaustiveness.md) |
| ADR-0089 | [Derived type operators: kebab-case vocabulary, projection over representation, and the non-shape roster](0089-derived-type-operators.md) |
| ADR-0090 | [Shape modifiers: the presence axis, the seal axis, and the alias prerequisite](0090-shape-modifiers.md) |
| ADR-0091 | [The hyphen reservation: a phpdoc type identifier containing `-` is vocabulary, never a class](0091-hyphen-reservation.md) |
| ADR-0092 | [Frozen generations: cross-run persistence by eager per-package artifacts, not a finer query graph](0092-frozen-generations.md) |
| ADR-0093 | [The value domain grows one bool literal; objects are spelled in the contract lane, not the value domain](0093-object-spelling-and-bool-literal.md) |
| ADR-0094 | [Platform constants: a generated table, a union by default, a pin by opt-in, and 64-bit integers](0094-platform-constants.md) |
| ADR-0095 | [Triage: a report over the check stream, never a second surface](0095-triage-report-over-the-check-stream.md) |
| ADR-0096 | [Discardable effects: a dead statement read off the label lattice, not off a curated boolean](0096-discardable-effects-and-dead-statements.md) |
| ADR-0097 | [`resource` is a type: one runtime kind, an identity on the heap, a state the heap carries](0097-resource-is-a-type.md) |
| ADR-0098 | [A place, not a variable, names a heap entity: the array element carrier](0098-places-name-heap-entities.md) |
| ADR-0099 | [A body's sites resolve once: reachable code, implicit user code and coverage gaps](0099-sites-resolve-once.md) |
| ADR-0100 | [Exhaustiveness has a floor: the maybe- siblings of the envelope checks, and destructors](0100-exhaustiveness-has-a-floor.md) |
| ADR-0101 | [A locale read is an effect, decided lexically: ambient settings, their labelled reads and writes, and the `%F` remedy](0101-ambient-settings-lexical-locale-read.md) |
| ADR-0102 | [A call's result is remembered on its key until a site invalidates it: the value-lane half of "remembering and forgetting"](0102-remembered-call-results.md) |
| ADR-0103 | [Jumps are credited by level](0103-jumps-are-credited-by-level.md) |
| ADR-0104 | [A read is judged at every position it is written, through its carrier](0104-a-read-is-judged-at-every-position-it-is-written.md) |
| ADR-0105 | [Trait members are composed at query time, and trait bodies are walked with an open receiver](0105-trait-members-are-composed-at-query-time.md) |
| ADR-0106 | [A condition narrows along its paths, and a stored condition is a condition](0106-a-condition-narrows-along-its-paths.md) |
| ADR-0107 | [Effect labels are spelled as PHPStan 2.4 spells them](0107-effect-labels-are-spelled-as-phpstan-spells-them.md) |
| ADR-0108 | [A project callee's writes are judged at the call edge](0108-a-project-callee-s-writes-are-judged-at-the-call-edge.md) |
| ADR-0109 | [The every-arm verdict is a definite finding, and a receiver is judged as the binding of its expression](0109-the-every-arm-verdict-is-a-definite-finding.md) |
| ADR-0110 | [Fact liveness: exposed names and same-statement writes](0110-fact-liveness.md) |
