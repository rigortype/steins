# Hierarchical effect labels: dot-path strings, prefix subsumption, open registry

> Amended 2026-12-10 by ADR-0107: the taxonomy and the core roots are ADR-0107's (labels spelled
> as PHPStan 2.4 spells them); the shape rules below (dot paths, prefix subsumption, an open
> registry) stand.

> Amended by ADR-0083: the taxonomy's shape is unchanged, but the `output`
> root it inherited from ADR-0008 is retired in favour of `io.output` (plus
> `io.input`) — so a bare `io` envelope now admits output.
>
> Amended by ADR-0046's 2026-09-26 amendment: `eval` joins the core roots as
> an escape hatch beside `ffi`, outside `io`.

Supersedes the enum sketch in ADR-0006/0008. Three pressures killed the enum:
PHP enums are closed-world, so ecosystem and **private effects** could never
be added without a Steins release; the name `Kind` collides with type
theory's kind (type-of-type) in a tool that talks type-system language; and
real consumers need finer granularity than flat colors (the
testability-split transform sends `nondet.time` to a PSR-20 clock but
`nondet.random` to `Random\Randomizer`; architecture policies target
`io.net.http`).

**Design**: an effect's canonical identity is a hierarchical dot-path string
— the **effect label** (the row-polymorphism literature's term). Envelope
checking uses **prefix subsumption**: a declared `io` admits an inferred
`io.net.http` — declarations stay coarse while the catalog stays fine, the
same gradient as annotation restraint. Class constants (`Effects::IO_NET_HTTP`)
are completion/typo sugar; the string is the canon. Typo safety is Steins'
own job: the **label registry** (core taxonomy ∪ plugin-registered labels,
via the ADR-0012 channel) is the set of known labels, and an unregistered
label is a diagnostic.

Core taxonomy (initial): `output`; `io` ⊃ `io.fs.read`, `io.fs.write`,
`io.net` ⊃ `io.net.http`, `io.db`, `io.process`; `global.read`,
`global.write`; `nondet` ⊃ `nondet.random`, `nondet.time`; `exit`; `mutate`.
Redis/APCu and friends are ecosystem labels shipped by plugins, not core —
even their classification judgment (is APCu `io` or `global`?) belongs to
the catalog side.

**Semantic labels** layer above transport labels: a SendGrid SDK call is
both `io.net.http` (transport) and `email.send` (meaning), declared
together. Policies and transforms can target the meaning ("no email from
the domain layer") instead of the plumbing — the private-effect use case
that closed enums made impossible.

`throw` remains outside the label vocabulary entirely (ADR-0006: one color,
one spelling — `@throws`).
