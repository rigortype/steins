//! The only place a lane's effect and throw rows are read (ADR-0099 §2). The
//! argument tables a call's operands are held to (`arg_reach`, the by-value
//! certification) are [`super::reach`]'s.
//!
//! Each function answers one question of the engine's body of knowledge on one
//! axis: what a builtin function, an engine method or an engine constructor does
//! (effect labels), what it raises (throw classes), and what a call site can
//! certify about it. The resolver ([`super::resolve_site`]) calls these and
//! attaches the answer to the site it returns, so a lane folds rows it was handed
//! and never asks the catalog.
//!
//! Both lanes know the same names ([`steins_catalog::knows`]); what differs is the
//! axis a row is read on. A known name the axis has no row for comes back as a
//! gap-bearing answer (`None`, or an `Err` naming the [`GapKind`]), never as an
//! empty row.

use steins_syntax::{CallPlaces, CallTarget, ConstArgs, ConstInt, Depth, RefTarget};

use crate::purity::WriteAt;
use crate::site::GapKind;

/// The effect label a by-ref write through an argument with this lvalue root
/// carries (ADR-0063 §2.3, ADR-0107 S3) — the **target leg** of the conditional
/// out-param row. `Ok(None)` for a write no caller can observe, and
/// `Err(GapKind::UnplacedWrite)` for a root the scan could not place.
///
/// Different contracts, so not a per-function flag: `preg_match($p, $s, $m)`
/// writes only the frame, `preg_match($p, $s, $this->m)` the receiver every
/// caller shares, `preg_match($p, $s, $m)` with `&$m` a parameter the caller's
/// binding, and `preg_match($p, $s, $_SESSION['m'])` interpreter-global state.
/// Upstream's split is by target too, so each is named as PHPStan names it.
///
/// Beside a `writes-args` label stands the index of the frame's parameter the write
/// lands in (issue #1275); every other label names none.
pub(crate) fn by_ref_label(
    target: RefTarget,
) -> Result<Option<(&'static str, Option<u16>)>, GapKind> {
    match target {
        RefTarget::Local => Ok(None),
        RefTarget::This => Ok(Some(("writes-this", None))),
        RefTarget::ByRefParam(param) | RefTarget::ParamObject(param) => {
            Ok(Some(("writes-args", Some(param))))
        }
        RefTarget::Superglobal | RefTarget::Static | RefTarget::Global => {
            Ok(Some(("writes-global", None)))
        }
        // A `new` object's property is unplaced to a builtin: only the call edge reads
        // the depth that drops a whole-property write on it (ADR-0108 §4).
        RefTarget::Unplaced | RefTarget::Fresh => Err(GapKind::UnplacedWrite),
    }
}

/// Where a by-ref write through the argument at `position` lands in the frame, and how
/// deep (issue #1275, ADR-0108 §2): `None` unless [`by_ref_label`] names `writes-args` or
/// `writes-this`. The depth is the one the argument reaches below its root, read off the
/// site's `places`; where they do not say, the deepest the root's place allows.
///
/// | target | written at |
/// |---|---|
/// | `ByRefParam(j)` | `j`, the argument's depth (`Path` unread) |
/// | `ParamObject(j)` | `j`, `Object` for `$o->p`, `Deep` below it (`Deep` unread) |
/// | `This` | `Object` for `$this->p`, `Deep` for anything else (`$this->p[0]`, `$this[]`) |
pub(crate) fn write_at(
    target: RefTarget,
    position: usize,
    places: Option<&CallPlaces>,
) -> Option<WriteAt> {
    let Ok(Some((label, param))) = by_ref_label(target) else { return None };
    let read = places.and_then(|places| places.args.as_ref()?.get(position)).map(|arg| arg.depth);
    let depth = match target {
        RefTarget::ByRefParam(_) => read.unwrap_or(Depth::Path),
        RefTarget::ParamObject(_) => read.map_or(Depth::Deep, |d| d.max(Depth::Object)),
        RefTarget::This if read == Some(Depth::Object) => Depth::Object,
        RefTarget::This => Depth::Deep,
        _ => return None,
    };
    debug_assert!(matches!(label, "writes-args" | "writes-this"));
    Some(WriteAt { param, depth })
}

/// Where the by-ref out-parameters of a call to `name` write in the frame
/// ([`write_at`]), in position order, each once. Empty where [`out_param_row`] reads no
/// argument.
pub(crate) fn out_write_ats(
    name: &str,
    arg_targets: Option<&[RefTarget]>,
    places: Option<&CallPlaces>,
) -> Vec<WriteAt> {
    let (Some(positions), Some(targets)) = (steins_catalog::out_params(name), arg_targets) else {
        return Vec::new();
    };
    let mut writes = Vec::new();
    for &p in positions {
        let Some(write) = targets.get(p).and_then(|&t| write_at(t, p, places)) else {
            continue;
        };
        if !writes.contains(&write) {
            writes.push(write);
        }
    }
    writes
}

/// The by-ref out-parameter labels a call to `name` carries, given the classified
/// argument list (ADR-0063 §2.3), and the gap of a written argument whose root the
/// scan could not place. `arg_targets` is `None` when positional mapping was
/// defeated by a named/spread argument — every conditional judgment is then
/// withheld, because `preg_match(matches: $m, …)` and `preg_match($p, $s)` cannot
/// be told apart by position and a guess in either direction is a lie.
pub(crate) fn out_param_row(
    name: &str,
    arg_targets: Option<&[RefTarget]>,
) -> (Vec<&'static str>, Option<GapKind>) {
    let (Some(positions), Some(targets)) = (steins_catalog::out_params(name), arg_targets) else {
        return (Vec::new(), None);
    };
    let (mut labels, mut gap): (Vec<&'static str>, _) = (Vec::new(), None);
    for &p in positions {
        // The arity leg: an argument that was not supplied is not written.
        let Some(&target) = targets.get(p) else { continue };
        match by_ref_label(target) {
            Ok(Some((label, _))) if !labels.contains(&label) => labels.push(label),
            Ok(_) => {}
            Err(kind) => gap = Some(kind),
        }
    }
    (labels, gap)
}

/// One [`CallTarget`] as the catalog spells it. The two crates keep their own tiny
/// enum on purpose: `steins-catalog` depends on nothing (it is a body of knowledge
/// about PHP, testable without a parser) and `steins-syntax` is the Mago-lowering
/// layer that knows no catalog, so the translation lives here, in the crate that
/// already depends on both.
fn stream_target(target: Option<&CallTarget>) -> Option<steins_catalog::StreamTarget<'_>> {
    match target? {
        CallTarget::Literal(s) => Some(steins_catalog::StreamTarget::Literal(s)),
        CallTarget::ConstFetch(s) => Some(steins_catalog::StreamTarget::Constant(s)),
        // A return-mode flag is no stream target (issue #352): `fopen($p, true)`
        // is a program with a type error, not a mode string, and the row keeps
        // its arg-blind default.
        CallTarget::Bool(_) => None,
    }
}

/// The effect labels a builtin `name` carries at one call: its unconditional
/// catalog color ([`steins_catalog::effect_labels`]) joined with the
/// **conditional** by-ref out-parameter color this particular call earns
/// ([`steins_catalog::out_params`]).
///
/// The two axes are independent and both may fire: `shuffle($this->rows)` is
/// `nondeterministic.random` *and* `writes-this`. Empty for a pure or uncatalogued builtin
/// called without an out-parameter. A written argument the scan could not place adds no
/// label here; [`out_param_row`] names its gap for the caller to record.
///
/// `const_args` is the third axis and the only one that can make a row *narrower*
/// (issues #318, #352): a wrapper-capable stream row is `io` until the call site
/// proves which channel it opens, and a dumper is `io.output.buffer` until the
/// call site proves return-mode — [`steins_catalog::narrowed_stream_labels`] and
/// [`steins_catalog::narrowed_output_labels`] are what read the two proofs. `None`
/// is the honest answer wherever the arguments are not in hand (a builtin passed
/// *as* a callback is invoked with arguments of the invoker's choosing, never ones
/// written here).
pub(crate) fn function_effects(
    name: &str,
    arg_targets: Option<&[RefTarget]>,
    const_args: Option<&ConstArgs>,
) -> Vec<&'static str> {
    let narrowed = const_args.and_then(|c| {
        steins_catalog::narrowed_stream_labels(
            name,
            stream_target(c.first.as_ref()),
            stream_target(c.second.as_ref()),
        )
    });
    // The output family's own narrowing (issue #352), on the same axis and with
    // the same syntactic bar: `print_r($x, true)` renders into a return value and
    // writes nothing. Disjoint from the stream narrowing above by name — no row
    // is both wrapper-capable and a dumper — so the two never contend.
    let return_mode =
        const_args.is_some_and(|c| matches!(c.second, Some(CallTarget::Bool(true))));
    let colored: &[&str] = match narrowed.as_deref() {
        Some(labels) => labels,
        None => steins_catalog::narrowed_output_labels(name, return_mode)
            .or_else(|| narrowed_setlocale(name, arg_targets, const_args))
            .or_else(|| narrowed_ini(name, arg_targets, const_args))
            .or_else(|| steins_catalog::effect_labels(name))
            .unwrap_or(&[]),
    };
    let mut labels: Vec<&'static str> = colored.to_vec();
    labels.extend(out_param_row(name, arg_targets).0);
    labels
}

/// A `setlocale` call's narrowed labels (ADR-0101): the locale write alone when
/// the call's one locale is a written non-empty string, which reads no
/// environment block. Needs the call's positional arity and its second argument,
/// so it answers `None` where either is unreadable.
fn narrowed_setlocale(
    name: &str,
    arg_targets: Option<&[RefTarget]>,
    const_args: Option<&ConstArgs>,
) -> Option<&'static [&'static str]> {
    let Some(CallTarget::Literal(locale)) = const_args?.second.as_ref() else { return None };
    steins_catalog::narrowed_setlocale_labels(name, locale, arg_targets?.len())
}

/// An `ini_get`, `ini_set`, `ini_alter` or `ini_restore` call's narrowed labels (ADR-0101 S6-core):
/// the read or write of the cell that owns the written option name. Needs the call's positional
/// arity and its first argument as a string literal, so it answers `None` where either is
/// unreadable, for a name no cell owns, and for a name that is no ini function.
fn narrowed_ini(
    name: &str,
    arg_targets: Option<&[RefTarget]>,
    const_args: Option<&ConstArgs>,
) -> Option<&'static [&'static str]> {
    let Some(CallTarget::Literal(option)) = const_args?.first.as_ref() else { return None };
    steins_catalog::narrowed_ini_labels(name, option, arg_targets?.len())
}

/// The classes a call to the builtin `name` raises, on the throw axis
/// (ADR-0099 §3.2, §3.3), or the gap that says the catalog cannot tell.
///
/// `call` is the call's argument facts: the positional arity (`None` for a named
/// or spread list) and the constant expressions its arguments are. It is `None`
/// where there are no arguments to read, a builtin handed over as a callback,
/// which its invoker calls with arguments of the invoker's choosing.
///
/// * A row, or the audited throwless table, answers ([`steins_catalog::throws_of`]);
///   a call below the arity that carries the value a row's class needs raises
///   less ([`steins_catalog::throws_at_arity`]).
/// * A name that raises only under a flag (`json_encode`, `json_decode`) answers
///   with its flag-free throws when the call shows its flags absent or a constant
///   expression without the flag, and is a [`GapKind::FlagDependentThrow`]
///   otherwise: flags the scan cannot read may hold `JSON_THROW_ON_ERROR`, and a
///   flag that is set makes the call raise a class this table does not state.
/// * Any other known name is a [`GapKind::NoThrowRow`]: unaudited, never throwless.
pub(crate) fn function_throws(
    name: &str,
    call: Option<(Option<usize>, &ConstArgs)>,
) -> Result<&'static [&'static str], GapKind> {
    let Some(gate) = steins_catalog::flag_gated_throw(name) else {
        // A row is the union over a name's call shapes, and a call below the
        // arity that carries the offending value raises less: `array_keys($a)`
        // copies keys, while `array_keys($a, $v)` compares `$v` with every element.
        let arity = call.and_then(|(arity, _)| arity);
        if let Some(narrow) = arity.and_then(|n| steins_catalog::throws_at_arity(name, n)) {
            return Ok(narrow);
        }
        return steins_catalog::throws_of(name).ok_or(GapKind::NoThrowRow);
    };
    let (arity, consts) = call.ok_or(GapKind::FlagDependentThrow)?;
    // A named or spread list hides which argument is the flags.
    let arity = arity.ok_or(GapKind::FlagDependentThrow)?;
    // An omitted flags argument is its default, `0`.
    let flags = if arity <= gate.position {
        Some(0)
    } else {
        let position = u8::try_from(gate.position).expect("a flags position is small");
        consts.ints.iter().find(|(p, _)| *p == position).and_then(|(_, expr)| eval_const_int(expr))
    };
    match flags {
        Some(flags) if flags & gate.flag == 0 => Ok(gate.base),
        _ => Err(GapKind::FlagDependentThrow),
    }
}

/// The value of a constant integer expression ([`ConstInt`]): a literal, an engine
/// constant the catalog states ([`steins_catalog::engine_constant`]), and their
/// `|`. `None` for a constant the catalog does not state an integer for (a user
/// `const`, an extension this build lacks): the flags are then unreadable.
pub(super) fn eval_const_int(expr: &ConstInt) -> Option<i64> {
    match expr {
        ConstInt::Int(v) => Some(*v),
        ConstInt::Const(name) | ConstInt::Global(name) => match steins_catalog::engine_constant(name)?.value? {
            steins_catalog::ConstValue::Int(v) => Some(v),
            _ => None,
        },
        ConstInt::Or(terms) => {
            terms.iter().try_fold(0, |acc, term| Some(acc | eval_const_int(term)?))
        }
    }
}

/// The positional index of the callback argument of the builtin invoker `name`
/// (`array_map`, `usort`, `call_user_func`).
pub(crate) fn invoker_callback_param(name: &str) -> Option<usize> {
    steins_catalog::invocation_shape(name).map(|shape| shape.callback_param)
}

/// What the engine's catalog says of a method of an engine class, for a receiver
/// that names its class `exact`ly or only as a bound.
pub(crate) enum MethodRow {
    /// The labels of the method's row.
    Labels(&'static [&'static str]),
    /// The method has a row, but a subclass of the bound may replace it: only a
    /// final method's row answers for a bound receiver (issue #847).
    Open,
    /// No row.
    Missing,
}

/// The effect row of `class::method` for a receiver that names its class
/// `exact`ly (`new Foo`, `Foo::`, `parent::`) or only as a bound (`$this`,
/// `self::`, a declared receiver), which a subclass declared anywhere may stand in
/// for and so reaches only a row no subclass can override
/// ([`steins_catalog::final_method_effect_labels`], issue #847). PHP refuses a
/// subclass that redeclares a final method, so whatever the walk passes on the
/// way, the engine's body is the one that runs.
pub(crate) fn method_effects(class: &str, method: &str, exact: bool) -> MethodRow {
    if exact {
        return match steins_catalog::method_effect_labels(class, method) {
            Some(labels) => MethodRow::Labels(labels),
            None => MethodRow::Missing,
        };
    }
    match steins_catalog::final_method_effect_labels(class, method) {
        Some(labels) => MethodRow::Labels(labels),
        None if steins_catalog::method_effect_labels(class, method).is_some() => MethodRow::Open,
        None => MethodRow::Missing,
    }
}

/// The effect row of an engine class's constructor.
pub(crate) fn constructor_effects(class: &str) -> Option<&'static [&'static str]> {
    steins_catalog::method_effect_labels(class, "__construct")
}

/// The throw row of an engine class's constructor.
pub(crate) fn constructor_throws(class: &str) -> Option<&'static [&'static str]> {
    steins_catalog::method_throws(class, "__construct")
}

/// Whether the builtin `name` called with `positional` positional arguments is
/// **certified pure at that arity** (issue #851, [`steins_catalog::pure_at_arity`]):
/// `array_keys($a)` copies keys, while `array_keys($a, $v)` compares `$v` loosely
/// with every element, which runs an object's `__toString`. The argument-blind
/// effect row therefore stays absent, and the effect lane asks again with the
/// call's arity. `positional` is the argument count; `None` (a named or spread
/// list) has no arity to read.
pub(crate) fn pure_at_call_arity(name: &str, positional: Option<usize>) -> bool {
    positional.is_some_and(|n| steins_catalog::pure_at_arity(name, n))
}

/// Whether the builtin `name` is certified pure **at a call site that rules out
/// every argument reaching user code** (issue #856,
/// [`steins_catalog::certified_at_call_site`]): the string family, whose `string`
/// parameters run an object's `__toString` under coercive typing. The caller then
/// holds the call to the reach rule.
pub(crate) fn certified_at_call_site(name: &str) -> bool {
    steins_catalog::certified_at_call_site(name)
}

/// Whether a call with no readable positional argument list (`positional` is
/// `None`) names a builtin the catalog certifies pure at **one** positional
/// argument (`array_keys`, the only such name): [`pure_at_call_arity`] declines
/// it only for want of an arity to read.
pub(crate) fn arity_defeated(name: &str, positional: Option<usize>) -> bool {
    positional.is_none() && steins_catalog::pure_at_arity(name, 1)
}

/// Whether the effect axis has a row for the builtin `name` of its own: an
/// effect colour or a by-ref out-parameter row. A known name without one is
/// certified at its call or a [`GapKind::NoEffectRow`].
pub(crate) fn has_effect_row(name: &str) -> bool {
    steins_catalog::effect_labels(name).is_some() || steins_catalog::out_params(name).is_some()
}

/// Whether `class` (an FQN, case-insensitive) is an **engine class**: a row of the mined
/// hierarchy, which is the pinned release's (`php-8.6.0`): a class, interface or enum its
/// stubs declare, a namespaced one under its namespace (`Random\RandomException`), a global
/// one under its bare name.
///
/// The hierarchy keys classes by FQN, so a name the user's namespace made up (`App\PDO`, or an
/// unimported `PDO` inside `namespace App`) is not in it. Membership is the pin's, not the
/// running engine's, as the catalog's function rows are: a class only php-src's development
/// branch declares is no row, and a class of an extension this build lacks is (ADR-0099 §3).
pub(crate) fn declares_engine_class(class: &str) -> bool {
    steins_catalog::builtin_class_display(class).is_some()
        || steins_catalog::builtin_class_supers(class).is_some()
}

/// The gap for a known name the catalog has no row for on `axis`'s side, at a
/// class the chain leaves the project at: the axis's missing-row kind when the
/// catalog knows the class at all, [`GapKind::UnknownClass`] when it does not (a
/// name nobody declares in the project, such as `new Engine`, is not thereby an
/// engine class).
pub(crate) fn missing_row(class: &str, axis: GapKind) -> GapKind {
    if declares_engine_class(class) { axis } else { GapKind::UnknownClass }
}
