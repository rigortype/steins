//! The effect tables of builtins (ADR-0018 labels, ADR-0021 argument-blind
//! upper bounds): [`effect_labels`] and its method-shaped twin
//! [`method_effect_labels`], the call-site narrowing of the wrapper-capable
//! stream rows ([`narrowed_stream_labels`], issue #318) and of the return-mode
//! dumpers ([`narrowed_output_labels`], issue #352), the two callback
//! shapes no parameter table can see ([`callables_in_array_param`],
//! [`variadic_tail_is_data`], issue #382), and the by-ref out-parameter rows
//! ([`out_params`], ADR-0063) with their written-when witnesses
//! ([`out_param_written_when`], ADR-0077) and the by-value certification
//! ([`by_value_arg`], ADR-0070).
//!
//! Two seams reach into the fold allowlist, and both read only [`foldable`]: a
//! foldable name is catalogued pure (`Some(&[])`), and a foldable name's
//! arguments are all by value. Folding is not the only road to `Some(&[])`: a
//! name the allowlist leaves out on purpose can be **certified pure** instead
//! (issue #851), and one, `array_keys`, only at a single arity
//! ([`pure_at_arity`]).

use crate::fold::foldable;

/// The precision cell's read (ADR-0101 §3.15): the float renderers read it when the value they
/// render is a float, `precision` or `serialize_precision` by the function, one label for both.
const PRECISION_READ: &[&str] = &["reads-global.precision"];
/// The dumpers write to the output channel beside it.
const OUTPUT_BUFFER_PRECISION_READ: &[&str] =
    &["io.output.buffer", "reads-global.precision"];

// ADR-0107 S4: the `mb_*` functions read upstream's `mbstring` part, which `default_charset`
// feeds; the HTML and `iconv_*` readers keep the encoding cell.
const MBSTRING_READ: &[&str] = &["reads-global.mbstring"];
const MBSTRING_READ_WRITE: &[&str] = &["reads-global.mbstring", "writes-global.mbstring"];

/// The effect labels (ADR-0018 hierarchical dot-paths) a builtin carries, or
/// `None` when **uncatalogued** (unknown effects, ADR-0005): `Some(&[])` is
/// catalogued-pure ([`foldable`] builtins and the `CERTIFIED_PURE` families),
/// `Some(&[label, …])` is a proven `effect.envelope-exceeded` violation from
/// `Pure`, `None` is no finding.
///
/// Matching is case-insensitive. Labels follow ADR-0018's taxonomy;
/// argument-dependent effects use the safe, argument-insensitive upper bound
/// (ADR-0021):
///
/// * Every **wrapper-capable** stream API (every filesystem row here) is
///   colored `io`, the parent of every channel a registered wrapper can reach
///   (issue #318): `file_get_contents('https://…')` is a network read, not a
///   filesystem one. A call site that *proves* its target narrows back down;
///   see [`narrowed_stream_labels`]. `session_start` is the one composite
///   exception.
/// * `print_r`/`var_export`/`var_dump` are `io.output.buffer`; the first two are
///   pure in return-mode, and a call site that *proves* the flag narrows the row
///   away — see [`narrowed_output_labels`] (issue #352). `var_dump` has no such
///   mode and keeps the row at every call site. They, `var_dump` and `debug_zval_dump` also read
///   the **precision cell** (below), which return mode does not remove.
/// * `sleep`/`usleep` are `sleep`, a root of their own: they pass time and write nothing
///   (ADR-0107), so `io` no longer admits them.
/// * The printf family reads the **locale cell** (ADR-0101): `sprintf` and
///   `vsprintf` are `reads-global.locale`, and `printf`/`vprintf` carry it
///   beside `io.output.buffer`, because `%f`, `%g` and `%G` render the locale's
///   decimal point; all four also read `reads-global.precision`, which a
///   `%s` of a float renders through. `localeconv`, `nl_langinfo` and `strcoll`
///   read the locale, and `setlocale` is `writes-global.locale` with a coarse
///   `reads-global` for the environment block it consults for `''` or `null`. Both reads of
///   the printf family are **conditional on the call** (a `'%d'` reads neither), so the row
///   is the upper bound a call site narrows and not a claim about every call: a literal
///   format with an `f`/`g`/`G` conversion proves the locale read, a literal that shows none
///   ([`format_reads_locale`](crate::format_reads_locale)) drops it, and a `%s` of a value
///   shown a float proves the precision read where one shown no float drops it. What the site
///   cannot decide is the `value-dependent-read` gap and never a label (ADR-0101 §3.2).
/// * The locale readers beyond printf (ADR-0101 §3.9, S4): `basename` reads the locale on every
///   call. `ctype_*` but `ctype_digit` and `ctype_xdigit`, `strnatcmp`, `strnatcasecmp`,
///   `escapeshellarg`, `strip_tags`, `parse_url`, `strftime` and `gmstrftime` (which also carry
///   the time family's labels), the sorts, `substr_compare` and `pathinfo` read it only
///   where the call reaches the routine that consults it: their row is the upper bound and a
///   call site proves, drops or gaps it as the printf family's is
///   ([`setting_read_gate`](crate::setting_read_gate)). `number_format` reads no setting and is
///   certified at the call site ([`certified_at_call_site`]).
/// * The preg family (ADR-0101 §3.10, S5): `preg_match`, `preg_match_all`, `preg_replace`,
///   `preg_replace_callback`, `preg_replace_callback_array`, `preg_filter`, `preg_split` and
///   `preg_grep` compile their pattern through the locale's character tables, so their row is
///   `reads-global.locale` as an upper bound, and the literal pattern decides it at the
///   call ([`pattern_reads_locale`](crate::preg::pattern_reads_locale)). `preg_quote` and the
///   two `preg_last_error*` readers compile nothing.
/// * The encoding readers (ADR-0101 §3.13, S6d; the cell split of ADR-0107 S4): the 42 `mb_*`,
///   `iconv_*` and HTML functions that take an `$encoding` carry `reads-global.mbstring` (the
///   `mb_*` ones, upstream's name) or `reads-global.encoding` (`iconv_*` and the HTML functions,
///   which read `default_charset` alone) as an upper bound, which the call site proves for an
///   omitted or `null` encoding, drops for a literal name, and leaves to the
///   `value-dependent-read` gap otherwise ([`setting_read_gate`](crate::setting_read_gate)).
///   `mb_internal_encoding`, `mb_regex_encoding`, `mb_http_output`, `mb_detect_order`,
///   `mb_language` and `mb_substitute_character` read the mbstring cell with no argument and
///   write it with one, `mb_convert_encoding` and `mb_scrub` read and write it,
///   `mb_regex_set_options` reads on every call, and `mb_ereg`, `mb_eregi`, `mb_ereg_replace`,
///   `mb_eregi_replace`, `mb_ereg_match` and `mb_split` read the mb-regex state the cell holds.
///   `iconv_set_encoding` writes the encoding cell.
/// * The time family (ADR-0101 §3.14, S6b-1): `date`, `idate`, `mktime`, `strtotime`, `getdate`,
///   `localtime` and `strftime` read the **timezone cell** on every call, and the clock only
///   where the timestamp is left out, so their row is `reads-global.timezone` beside
///   `nondeterministic.time` as an upper bound and a literal timestamp drops the clock
///   ([`clock_gate`](crate::clock_gate)). `gmdate`, `gmmktime` and `gmstrftime` read UTC and carry
///   the clock alone. `date_default_timezone_get` reads the cell and `date_default_timezone_set`
///   writes it; `checkdate` reads nothing. `date_create*` and the `DateTime` constructors
///   (S6b-2, ADR-0101 §3.17) carry both as the upper bound their call site narrows
///   ([`date_gate`](crate::date_gate)).
/// * The float renderers (ADR-0101 §3.15, S6a): `strval`, `settype`, `implode`, `join`, `print_r`,
///   `var_export`, `json_encode`, `serialize`, `var_dump` and `debug_zval_dump` read
///   `reads-global.precision` when the value they render is a float (`precision` for the
///   first four and `print_r`, `serialize_precision` for the rest; the one cell stands for both).
///   The read is **value-conditional**, so the row is the upper bound and the call site decides
///   it ([`precision_gate`](crate::precision_gate)). `number_format` and `round` read neither
///   entry, `strval($int)` and `json_encode($int)` render no float, and the operators (`(string)
///   $f`, `"$f"`, `.`, `echo`) are no calls and stay unlabelled under D4.
/// * `curl_exec` keeps `io.output` arg-blind (only `CURLOPT_RETURNTRANSFER`
///   suppresses it); `system`/`passthru` take parent `io.output` since
///   OB-capturability evidence for a relayed child's output is split
///   (ADR-0083 over-approximates toward unmaskable).
///
/// `exit`/`die` are **language constructs**, never reach this table; the
/// effects pass detects them structurally (ADR-0019 rule 4).
#[must_use]
pub fn effect_labels(name: &str) -> Option<&'static [&'static str]> {
    const EMPTY: &[&str] = &[];
    const NONDET_RANDOM: &[&str] = &["nondeterministic.random"];
    const NONDET_TIME: &[&str] = &["nondeterministic.time"];
    const IO_OUTPUT_BUFFER: &[&str] = &["io.output.buffer"];
    const IO: &[&str] = &["io"];
    const GLOBAL_WRITE: &[&str] = &["writes-global"];
    const GLOBAL_READ: &[&str] = &["reads-global"];
    // Ambient settings (ADR-0101): the locale cell, read implicitly by the
    // printf family's `f`/`g`/`G` conversions and by the locale readers, and
    // rewritten by `setlocale`.
    const LOCALE_READ: &[&str] = &["reads-global.locale"];
    // `strftime` and `gmstrftime` name the days and months by the locale (`LC_TIME`) and, with
    // no timestamp, read the clock: the locale read beside the time family's argument-blind
    // `nondeterministic.time` (ADR-0101 §3.9, §3.14).
    const LOCALE_READ_CLOCK: &[&str] = &["reads-global.locale", "nondeterministic.time"];
    const LOCALE_TIMEZONE_READ_CLOCK: &[&str] =
        &["reads-global.locale", "reads-global.timezone", "nondeterministic.time"];
    // The timezone cell (ADR-0101 §3.14): the default zone `date_default_timezone_set` and the
    // `date.timezone` ini leave, read by every function that formats or builds a local time.
    const TIMEZONE_READ: &[&str] = &["reads-global.timezone"];
    const TIMEZONE_WRITE: &[&str] = &["writes-global.timezone"];
    const TIMEZONE_READ_CLOCK: &[&str] = &["reads-global.timezone", "nondeterministic.time"];
    // The printf family also reads the `precision` ini when a `%s` renders a float
    // (`ini_set('precision', '3')` turns `1234.5678` into `1.23E+3`), the first
    // row to colour that cell (ADR-0101 D4, S3). Both reads are conditional on the
    // call, so the row is only the upper bound: the call site proves, drops or
    // gaps each of them (`format_reach`'s reading, `Frame::float_class`).
    const PRINTF_READS: &[&str] = &["reads-global.locale", "reads-global.precision"];
    // `setlocale` also reads the environment block when its locale is `''` or
    // `null` (`putenv("LC_ALL=fr_FR.ISO8859-1"); setlocale(LC_ALL, "")` answers
    // `fr_FR`), so the row carries the env cell's read (ADR-0101 S6c) beside the write.
    const LOCALE_WRITE_ENV: &[&str] = &["writes-global.locale", "reads-global.env"];
    // The environment block (ADR-0101 S6c): `getenv` reads it at every arity and `putenv` writes
    // it. `$_ENV` is a startup copy that no call here reaches, so no row names it.
    const ENV_READ: &[&str] = &["reads-global.env"];
    const ENV_WRITE: &[&str] = &["writes-global.env"];
    // The encoding cell (ADR-0101 S6d): the default charset the `mb_*`, `iconv_*` and HTML
    // functions fall back to, and the mb-regex state. A reader that takes an `$encoding` carries
    // the read as an upper bound and the call site decides it (`setting_read_gate`); an accessor
    // carries the read and the write, and the call site drops the one its arity rules out.
    const ENCODING_READ: &[&str] = &["reads-global.encoding"];
    const ENCODING_WRITE: &[&str] = &["writes-global.encoding"];
    // `printf`/`vprintf` write their rendering to the output channel AND read
    // the locale while rendering.
    const OUTPUT_BUFFER_PRINTF_READS: &[&str] = &[
        "io.output.buffer",
        "reads-global.locale",
        "reads-global.precision",
    ];
    const IO_SIGNAL: &[&str] = &["io.process.signal"];
    const HEADERS_WRITE: &[&str] = &["writes-global.headers"];
    const IO_IPC: &[&str] = &["io.process.ipc"];
    // `session_start` is composite (effects_gaps.md): file handler (`io.files.write`), plus
    // the `Set-Cookie` header and `$_SESSION`/ini mutation, which bare `writes-global` covers.
    const SESSION: &[&str] = &["io.files.write", "writes-global"];
    // Runs a child process and relays its output; unsettled OB-capturability
    // keeps parent `io.output` rather than `.buffer` (ADR-0083).
    const PROCESS_TO_OUTPUT: &[&str] = &["io.process", "io.output"];
    // Runs a child and hands its output BACK — captured, returned, or piped —
    // so the parent's own output channel is untouched.
    const IO_PROCESS: &[&str] = &["io.process"];
    // Talks to a database server. Named apart from the method-side `IO_DB` so
    // the two tables can be read side by side without one shadowing the other.
    const IO_DB_LABELS: &[&str] = &["io.db"];
    // `curl_exec`: response body to output unless `CURLOPT_RETURNTRANSFER`.
    const NET_TO_OUTPUT: &[&str] = &["io.network", "io.output"];

    let colored: Option<&'static [&'static str]> = match name.to_ascii_lowercase().as_str() {
        "rand" | "mt_rand" | "random_int" | "random_bytes" | "uniqid" | "shuffle" => {
            Some(NONDET_RANDOM)
        }
        // The time family (ADR-0021, ADR-0101 §3.14). `time`, `microtime` and `hrtime` read the
        // clock on every call. The functions that format or build a local time read the
        // **timezone cell** on every call (`get_timezone_info()`), and the clock only where the
        // call leaves a timestamp out, so their row is the upper bound over both and the call site
        // drops `nondeterministic.time` where a literal timestamp is supplied (`clock_gate`).
        // The `gm*` spellings read UTC, not the cell: `gmdate` and `gmmktime` carry the clock.
        // `mktime` keeps `nondeterministic.time` at every arity (the seed's DST flag, `ClockGate`).
        "time" | "microtime" | "hrtime" | "gmdate" | "gmmktime" => Some(NONDET_TIME),
        "date" | "mktime" | "strtotime" | "idate" | "getdate" | "localtime" => {
            Some(TIMEZONE_READ_CLOCK)
        }
        // The function spellings of `new DateTime(...)` and of the static
        // `createFromFormat` factories (issue #848), on the constructors' row (ADR-0101
        // §3.17): the default zone unless a `DateTimeZone` is passed or the string names
        // its zone and every field, and the clock unless the string or the format's reset
        // fills every field. The row is the upper bound and the call site narrows it
        // (`date_gate`).
        "date_create" | "date_create_immutable" | "date_create_from_format"
        | "date_create_immutable_from_format" => Some(TIMEZONE_READ_CLOCK),
        // The **wrapper-capable** family (issue #318): every filesystem row.
        // Each reaches whatever the stream layer resolves its target to, so the
        // argument-blind row can only be the `io` parent (a stricter row would
        // hide a network read under `io.files.read`). [`narrowed_stream_labels`]
        // gives back the precise label once a call site proves its target.
        "file_get_contents" | "file_put_contents" | "fopen" | "copy" | "rename" | "readfile"
        | "fpassthru" | "fread" | "fgets" | "fwrite" | "fputs" | "unlink" | "mkdir" | "rmdir"
        | "touch" | "scandir" | "file_exists" | "is_file" | "is_dir" => Some(IO),
        "flush" | "ob_flush" => Some(IO_OUTPUT_BUFFER),
        // The printf family reads the locale's decimal point under `%f`, `%g`
        // and `%G` (issue #991, ADR-0101 §2.4), and the `precision` ini under a
        // `%s` of a float (D4). The row is argument-blind and keeps both reads at
        // every call; a literal format that shows no such conversion drops the
        // locale read where the call site reads the format
        // ([`format_reads_locale`](crate::format_reads_locale)), and `%s` values
        // shown not to be floats drop the precision read. `sprintf` is on
        // the fold allowlist, which is permission and not a promise: this row
        // answers ahead of the allowlist's empty one, and the fold seam refuses
        // a format that keeps the read. `fprintf` and `vfprintf` have no row
        // (issue #989).
        "printf" | "vprintf" => Some(OUTPUT_BUFFER_PRINTF_READS),
        "sprintf" | "vsprintf" => Some(PRINTF_READS),
        // The other readers of the cell: `localeconv` and `nl_langinfo` report
        // it, `strcoll` collates by it.
        "localeconv" | "nl_langinfo" | "strcoll" => Some(LOCALE_READ),
        // `basename` reads the locale on every call: `php_basename` consults the
        // locale-derived `CG(ascii_compatible_locale)` before it looks at a byte, and walks
        // `php_mblen` where it is false (ADR-0101 §3.9, issue #1000, S4).
        "basename" => Some(LOCALE_READ),
        // The readers whose read the call decides (`setting_read_gate`): the row is the upper
        // bound, and the call site proves it, drops it or gaps it. A mode argument selects it
        // (the sorts under `SORT_LOCALE_STRING` and `SORT_NATURAL`, `pathinfo` unless only the
        // directory name is asked for; `substr_compare` when case-insensitive, and a sort under
        // `SORT_STRING | SORT_FLAG_CASE`, read only on an engine older than GH-24552 and stay
        // undecided), or the
        // content the call hands the routine does: `ctype_*` classify a non-empty string or a
        // small `int` and return `false` for every other type before a table, `strnatcmp` and
        // `strnatcasecmp` return on an empty operand, `escapeshellarg` walks `php_mblen` over
        // a non-empty string, `strip_tags` calls `isspace` after a `<`, `parse_url` calls
        // `isalpha` over a scheme and `iscntrl` over each component, and `strftime` reads the
        // locale for the conversions that name it. `ctype_digit` and `ctype_xdigit` are absent:
        // C fixes their sets in every locale and none moved.
        "ctype_alnum" | "ctype_alpha" | "ctype_cntrl" | "ctype_graph" | "ctype_lower"
        | "ctype_print" | "ctype_punct" | "ctype_space" | "ctype_upper" | "strnatcmp"
        | "strnatcasecmp" | "escapeshellarg" | "strip_tags" | "parse_url" | "sort" | "rsort"
        | "asort" | "arsort" | "ksort" | "krsort" | "substr_compare" | "pathinfo" => {
            Some(LOCALE_READ)
        }
        // The preg family compiles its pattern through one compiler, which asks the tables
        // `pcre2_maketables()` builds from the process locale once a script has called
        // `setlocale` (ADR-0101 §3.10, S5). The row is the upper bound and the literal pattern
        // decides it at the call site (`setting_read_gate`, `pattern_reads_locale`): `\w`, `\s`,
        // `\b` and the POSIX classes, a caseless flag where a letter can match, and the `x` flag
        // over a byte of `0x80..=0xFF` read; `u` and a leading `(*UCP)` exempt the classes but
        // not the caseless flag or the `x` flag. `preg_quote` compiles nothing and keeps its
        // empty row, and so do `preg_last_error` and `preg_last_error_msg`. The
        // names that were `{}` through the fold allowlist (`preg_match`, `preg_match_all`,
        // `preg_split`) or only an out-parameter row (`preg_replace` and its kin) read the
        // locale as `sprintf` did.
        "preg_match" | "preg_match_all" | "preg_replace" | "preg_replace_callback"
        | "preg_replace_callback_array" | "preg_filter" | "preg_split" | "preg_grep" => {
            Some(LOCALE_READ)
        }
        // The clock too, as the time family's `nondeterministic.time` (dropped by a supplied
        // timestamp); the locale half is decided by the format (`strftime_reads`). `strftime` also
        // reads the timezone cell (`php_strftime` takes `get_timezone_info()` unless `gmt`), and
        // `gmstrftime` formats UTC and does not.
        "strftime" => Some(LOCALE_TIMEZONE_READ_CLOCK),
        "gmstrftime" => Some(LOCALE_READ_CLOCK),
        // Shell out and relay the child's output (ADR-0083).
        "system" | "passthru" => Some(PROCESS_TO_OUTPUT),
        // Shell out and DO NOT relay: `exec` captures into its by-ref array and
        // returns the last line, `shell_exec` returns the whole output as a
        // string, and `popen`/`proc_open` hand back pipes for the caller to read
        // (effects_gaps.md's seeding gap — the label existed, the rows did not).
        // So the parent's own output is untouched and `io.process` stands alone:
        // the child still runs, which is the effect a purity envelope is about.
        // A relayed child is `system`/`passthru` above, and that difference is
        // exactly why these are not simply added to that row.
        "exec" | "shell_exec" | "popen" | "proc_open" => Some(IO_PROCESS),
        "curl_exec" => Some(NET_TO_OUTPUT),
        "error_log" | "syslog" => Some(IO),
        "sleep" | "usleep" => Some(&["sleep"]),
        // `ini_alter` is `ini_set` under another name, and `ini_restore` puts an entry back: both
        // rewrite the entry they name. The row is the coarse write; a call that spells a literal
        // option name a cell owns narrows to that cell's write ([`narrowed_ini_labels`], ADR-0101
        // S6-core), as `ini_get` narrows its read.
        "ini_set" | "ini_alter" | "ini_restore" => Some(GLOBAL_WRITE),
        // `date_default_timezone_set` rewrites the timezone cell (ADR-0101 §3.14) and reads
        // nothing; `date_default_timezone_get` reports it.
        "date_default_timezone_set" => Some(TIMEZONE_WRITE),
        "date_default_timezone_get" => Some(TIMEZONE_READ),
        // `putenv` rewrites the environment block, the env cell's write (ADR-0101 S6c); the
        // entry it names is the one `getenv` reads back.
        "putenv" => Some(ENV_WRITE),
        // `setlocale` rewrites the locale cell, and with `''` or `null` as its
        // locale it also takes the name from the environment block, a read of the
        // env cell (ADR-0101 S6c). The row is argument-blind, so both stand at every call.
        // A call whose only locale is a written non-empty string reads no
        // environment, and [`narrowed_setlocale_labels`] drops the env read
        // there. `setlocale($c, '0')`, which only queries
        // the cell, narrows to the locale read alone (ADR-0101 D6, S4).
        "setlocale" => Some(LOCALE_WRITE_ENV),
        // Process-global state, no channel: seeding pair replaces RNG state;
        // `clearstatcache` empties the stat cache. Drawing stays `nondeterministic.random`.
        "srand" | "mt_srand" | "clearstatcache" => Some(GLOBAL_WRITE),
        // Handler and wrapper REGISTRATION (effects_gaps.md §5): each writes a
        // slot of the engine's own dispatch table, which every later call in the
        // process reads. `writes-global` is the honest coarse colour — a finer
        // node would claim a channel these do not touch by themselves.
        //
        // The write is the effect, not the eventual call: `register_shutdown_function`
        // additionally carries the callback into shutdown (ADR-0033's deferred
        // invoker), and `stream_wrapper_register` re-points a SCHEME, so a later
        // `file_get_contents('foo://x')` runs user code — which is why `io` is
        // the arg-blind colour on the stream family and why this row is a write
        // rather than an `io` of its own.
        "set_error_handler" | "set_exception_handler" | "spl_autoload_register"
        | "spl_autoload_unregister" | "stream_wrapper_register" | "stream_wrapper_unregister"
        | "stream_wrapper_restore" | "register_shutdown_function" | "register_tick_function"
        | "unregister_tick_function" => Some(GLOBAL_WRITE),
        // The procedural database families (effects_gaps.md's last seeding gap).
        // `io.db` has existed since ADR-0018 and `PDO`'s methods return it; the
        // procedural spellings returned nothing, so `mysqli_query($c, $sql)` in
        // a declared-pure function said nothing while `$pdo->query($sql)` did.
        //
        // The rule is **talks to the server**: opening or closing a connection,
        // sending a statement, and the transaction control that sends `COMMIT`
        // or `ROLLBACK`. Async sends are the same wire traffic under a different
        // name, and `mysqli_poll`/`pg_get_result` read it back.
        "mysqli_connect" | "mysqli_real_connect" | "mysqli_close" | "mysqli_ping"
        | "mysqli_query" | "mysqli_real_query" | "mysqli_multi_query" | "mysqli_execute_query"
        | "mysqli_prepare" | "mysqli_stmt_prepare" | "mysqli_execute" | "mysqli_stmt_execute"
        | "mysqli_stmt_send_long_data" | "mysqli_reap_async_query" | "mysqli_poll"
        | "mysqli_commit" | "mysqli_rollback" | "mysqli_begin_transaction" | "mysqli_autocommit"
        | "pg_connect" | "pg_pconnect" | "pg_close" | "pg_ping" | "pg_connection_reset"
        | "pg_query" | "pg_query_params" | "pg_exec" | "pg_prepare" | "pg_execute"
        | "pg_send_query" | "pg_send_query_params" | "pg_send_prepare" | "pg_send_execute"
        | "pg_get_result" | "pg_cancel_query" | "pg_flush"
        | "pg_copy_from" | "pg_copy_to" | "pg_put_line" | "pg_end_copy"
        | "odbc_connect" | "odbc_pconnect" | "odbc_close" | "odbc_exec" | "odbc_do"
        | "odbc_prepare" | "odbc_execute" | "odbc_commit" | "odbc_rollback"
        | "odbc_autocommit" => Some(IO_DB_LABELS),
        // The encoding cell (ADR-0101 §3.13, S6d). A function that takes an `$encoding` reads the
        // cell where the argument is omitted or `null` (the HTML functions also for `''`), so its
        // row is the upper bound and the call site proves, drops or gaps the read
        // ([`setting_read_gate`](crate::setting_read_gate)); the 42 names are the classes of
        // `setting_reads/encoding.rs`. `mb_ereg` and its kin compile under the mb-regex
        // encoding and options, which the cell holds, and read it on every call.
        "mb_check_encoding" | "mb_chr" | "mb_ord" | "mb_strcut" | "mb_stripos" | "mb_strlen"
        | "mb_strpos" | "mb_strripos" | "mb_strrpos" | "mb_strwidth" | "mb_substr_count"
        | "mb_convert_case" | "mb_convert_kana"
        | "mb_decode_numericentity" | "mb_encode_numericentity" | "mb_lcfirst" | "mb_ltrim"
        | "mb_rtrim" | "mb_str_pad" | "mb_str_split" | "mb_strimwidth"
        | "mb_stristr" | "mb_strrchr" | "mb_strrichr" | "mb_strstr" | "mb_strtolower"
        | "mb_strtoupper" | "mb_substr" | "mb_trim" | "mb_ucfirst"
        | "mb_ereg" | "mb_eregi" | "mb_ereg_replace" | "mb_eregi_replace" | "mb_ereg_match"
        | "mb_split" => Some(MBSTRING_READ),
        "htmlspecialchars" | "htmlentities" | "html_entity_decode" | "get_html_translation_table"
        | "iconv_strlen" | "iconv_strpos" | "iconv_strrpos" | "iconv_substr"
        | "iconv_mime_decode" | "iconv_mime_decode_headers" | "iconv_get_encoding" => {
            Some(ENCODING_READ)
        }
        // `php_mb_convert_encoding_ex` adds to `MBSTRG(illegalchars)`, the counter
        // `mb_get_info('illegal_chars')` and the zero-argument `mb_check_encoding()` read.
        // `mb_chr` restores it and the other readers never reach the function.
        "mb_convert_encoding" | "mb_scrub" => Some(MBSTRING_READ_WRITE),
        // The accessors return the current value with no argument and set it with one, and
        // `mb_regex_set_options` returns the previous options whatever it is given.
        "mb_internal_encoding" | "mb_regex_encoding" | "mb_http_output" | "mb_detect_order"
        | "mb_language" | "mb_substitute_character" | "mb_regex_set_options" => {
            Some(MBSTRING_READ_WRITE)
        }
        // Rewrites an `iconv.*_encoding` ini entry.
        "iconv_set_encoding" => Some(ENCODING_WRITE),
        // `getenv` reads the environment block at every arity (ADR-0101 S6c): `getenv()` lists
        // it, `getenv($name)` and `getenv($name, true)` read one entry of it.
        "getenv" => Some(ENV_READ),
        "ini_get" => Some(GLOBAL_READ),
        // Signal delivery/handling (effects_gaps.md §1); pcntl/posix functions.
        "pcntl_signal" | "pcntl_signal_dispatch" | "pcntl_alarm" | "pcntl_async_signals"
        | "pcntl_sigprocmask" | "pcntl_sigwaitinfo" | "posix_kill" => Some(IO_SIGNAL),
        // HTTP response-header mutation (effects_gaps.md §2).
        "header" | "header_remove" | "setcookie" | "setrawcookie"
        | "http_response_code" => Some(HEADERS_WRITE),
        // System-V / shared-memory IPC (effects_gaps.md §4).
        "shmop_write" | "shmop_read" | "sem_acquire" | "sem_release" | "msg_send"
        | "msg_receive" => Some(IO_IPC),
        "session_start" => Some(SESSION),
        _ => None,
    };

    colored
        .or_else(|| precision_row(name).or_else(|| ini_row(name)).or_else(|| scale_free_row(name)))
        .or_else(|| (foldable(name) || certified_pure(name)).then_some(EMPTY))
}

/// The residue cell's rows (ADR-0101 §3.16, S6e): the bcmath functions read the scale cell where
/// their `$scale` is omitted or `null` ([`setting_read_gate`](crate::setting_read_gate)), and
/// `bcscale` and `error_reporting` read it on every call and write it when given a value. The
/// `include_path` pair reads and writes its entry on every call (`set_include_path` returns the
/// old value), `set_time_limit` writes `max_execution_time`, and `ini_get_all` reads the parent
/// `reads-global`: its default lists every entry, `precision` and `date.timezone` among
/// them, so no one cell names its read.
/// The scale-free bcmath rounders (PHP 8.4+, ADR-0101 §3.20): `bcceil`, `bcfloor` and `bcround`
/// take no scale and read no cell, witnessed under `bcscale` 0 and 7 and under two default zones
/// and two clocks, so they carry the empty row. A malformed number raises `ValueError`, which the
/// throw table states, not this row.
fn scale_free_row(name: &str) -> Option<&'static [&'static str]> {
    const EMPTY: &[&str] = &[];
    match name.to_ascii_lowercase().as_str() {
        "bcceil" | "bcfloor" | "bcround" => Some(EMPTY),
        _ => None,
    }
}

fn ini_row(name: &str) -> Option<&'static [&'static str]> {
    const INI_READ: &[&str] = &["reads-global.ini"];
    const INI_WRITE: &[&str] = &["writes-global.ini"];
    const INI_READ_WRITE: &[&str] = &["reads-global.ini", "writes-global.ini"];
    const SETTING_READ: &[&str] = &["reads-global"];
    match name.to_ascii_lowercase().as_str() {
        "bcadd" | "bccomp" | "bcdiv" | "bcdivmod" | "bcmod" | "bcmul" | "bcpow" | "bcpowmod"
        | "bcsqrt" | "bcsub" => Some(INI_READ),
        "bcscale" | "error_reporting" | "set_include_path" => Some(INI_READ_WRITE),
        "get_include_path" => Some(INI_READ),
        "set_time_limit" => Some(INI_WRITE),
        "ini_get_all" => Some(SETTING_READ),
        _ => None,
    }
}

/// The float renderers' rows (ADR-0101 §3.15, S6a): they read the precision cell when the value
/// they render is a float, an upper bound the call site decides ([`precision_gate`]). The dumpers
/// write to the output channel beside it, and `print_r` and `var_export` in return mode lose
/// that label alone ([`narrowed_output_labels`]).
///
/// [`precision_gate`]: crate::precision_gate
fn precision_row(name: &str) -> Option<&'static [&'static str]> {
    match name.to_ascii_lowercase().as_str() {
        "print_r" | "var_dump" | "var_export" | "debug_zval_dump" => {
            Some(OUTPUT_BUFFER_PRECISION_READ)
        }
        "strval" | "implode" | "join" | "json_encode" | "serialize" | "settype" => {
            Some(PRECISION_READ)
        }
        _ => None,
    }
}

/// The builtins **certified pure** without being [`foldable`] (issue #851,
/// ADR-0021's 2026-10-01 amendment): each answers [`effect_labels`] with the
/// empty row.
///
/// The fold allowlist answers a different question — is this name safe and
/// worth executing in the sidecar — and purity is only one of its
/// preconditions. These names are pure and deliberately not folded: narrowing
/// answers a type predicate and shape projection answers an array reader, so
/// executing either would add nothing. Before this list, "catalogued pure"
/// meant "on the fold allowlist", and a body calling `is_int()` was `…?`.
///
/// # What certifies a name
///
/// At `PINNED_PHP`, php-src shows that the call, for **every** argument its
/// parameter types accept:
///
/// * **runs no userland.** No `callable` parameter; no `string` parameter,
///   since the coercive mode converts an object argument through its
///   `__toString`; no loose comparison or string cast of an argument, which
///   reaches the same method; no class lookup, which autoloads; and no read
///   of an object's property table, which initializes a lazy object;
/// * **takes no reference**;
/// * **reads only its arguments**: no ini setting, locale, clock, environment,
///   superglobal, engine symbol table or error state;
/// * **performs no I/O**;
/// * **throws nothing** but the `TypeError` its parameter types already state.
///   Certification says nothing about throws, though: a name is throwless only
///   where the audited table says so ([`throws_of`](crate::throws_of)), and a
///   missing [`builtin_throws`](crate::builtin_throws) row is a coverage gap.
///
/// A diagnostic raised on bad input does **not** disqualify a name: an
/// `E_WARNING` or `E_DEPRECATED` runs an installed error handler, and that
/// handler's effects belong to its registration (`set_error_handler` is
/// `writes-global`), as they do for every diagnostic the language's own
/// operators raise. The fold allowlist's rows hold the same rule
/// (`preg_match` warns on a bad pattern, `strlen(null)` is deprecated).
/// `array_flip` (a value neither `int` nor `string`), `array_key_exists` and
/// `key_exists` (a `null` or fractional key) are the members that can raise
/// one.
///
/// PHPStan's `hasSideEffects => false` agrees on every name below. It is
/// corroboration, not the source of record: it says the same of `current`,
/// `key`, `get_class` and `array_keys` in every form, which the evidence
/// below refuses.
///
/// # The two families
///
/// * **Type questions.** The `is_*` type predicates read the zval's type tag
///   and nothing else: `is_numeric` parses a string with the engine's own
///   locale-independent `zend_strtod`; `is_iterable` and `is_countable` test
///   the class's interfaces and handlers, never calling `getIterator()` or
///   `count()`; `is_resource` reads the resource's own closed state.
///   `get_debug_type` names the type from the same tag (its sibling
///   `gettype` is already [`foldable`]).
/// * **Array readers.** ADR-0070's certified readers and presence predicates,
///   each taking its container as `array`, so an object never reaches them.
///   Each copies, reorders or tests keys and values without comparing or
///   converting a value. `array_keys` belongs here only at one argument; see
///   [`pure_at_arity`].
///
/// # Deliberately absent
///
/// * `current` and `key` accept an object, read its property table, and so
///   run a lazy object's initializer.
/// * `get_class()` with no argument throws `Error` outside a class, which no
///   throw row records.
/// * `is_callable`, `is_a`, `is_subclass_of`, `get_parent_class`,
///   `class_exists` and the other `*_exists` questions autoload a class named
///   by a string, and `defined`/`function_exists` read engine symbol tables
///   that a later declaration changes.
/// * `array_combine` casts values, so an object value runs its `__toString`;
///   `array_search` compares them, and is certified at a call site instead
///   ([`CERTIFIED_AT_CALL_SITE`]).
/// * The string family (`strcmp`, `ord`, `dirname`, …), for the `__toString`
///   its `string` parameters run under coercive typing.
/// * `spl_object_id` and `spl_object_hash` answer object identity, which
///   ADR-0008 counts as `nondeterministic`.
///
/// Every name is matched case-insensitively, and an alias is listed with its
/// target, since [`effect_labels`] matches a spelling.
const CERTIFIED_PURE: &[&str] = &[
    // Type questions.
    "is_string",
    "is_int",
    "is_integer", // = is_int
    "is_long",    // = is_int
    "is_float",
    "is_double",  // = is_float
    "is_bool",
    "is_array",
    "is_null",
    "is_object",
    "is_scalar",
    "is_numeric",
    "is_iterable",
    "is_countable",
    "is_resource",
    "get_debug_type",
    // Array readers.
    "array_first",
    "array_last",
    "array_key_first",
    "array_key_last",
    "array_values",
    "array_flip",
    "array_reverse",
    "array_slice",
    "array_key_exists",
    "key_exists", // = array_key_exists
    "array_is_list",
];

/// Whether `name` is on [`CERTIFIED_PURE`] (case-insensitive).
pub(crate) fn certified_pure(name: &str) -> bool {
    CERTIFIED_PURE.iter().any(|&f| name.eq_ignore_ascii_case(f))
}

/// The builtins **certified pure at a call site** (issue #856, ADR-0021's
/// second 2026-10-01 amendment): their own effects are certified as
/// [`CERTIFIED_PURE`]'s are, and a call to one is pure only where the call site
/// rules out every argument that can reach user code
/// ([`arg_reach`](crate::arg_reach)). [`effect_labels`] does not list them, so
/// no pass reads them as known builtins argument-blind; the effects pass asks
/// [`certified_at_call_site`] of a call it could not resolve.
///
/// These are the string family #851 left out for its `string` parameters,
/// whose coercion runs an object's `__toString`. Each member's php-src body at
/// `PINNED_PHP` reads only its arguments, byte by byte or through the
/// engine's ASCII case folding, takes no reference and performs no I/O:
///
/// * `strcmp`, `strncmp`, `strcasecmp`, `strncasecmp`: `zend_binary_strcmp`
///   and its siblings in `Zend/zend_operators.c`, the case-insensitive pair
///   through `zend_tolower_ascii`;
/// * `strspn`, `strcspn`: `php_strspn_strcspn_common`, a byte table;
/// * `substr_count`, `ord`, `chr`, `bin2hex`, `hex2bin`: byte loops;
/// * `dirname`: `zend_dirname`, separator scanning;
/// * `unpack`: `ext/standard/pack.c`, the format read byte by byte;
/// * `array_search` (issue #860): `_php_search_array` in `ext/standard/array.c`
///   compares the needle with each element, by `fast_is_identical_function`
///   when the strict flag is true and by `fast_equal_check_function` when it is
///   not, and writes nothing. A loose comparison of an object with a string
///   runs `__toString`, which is the reach the call-site rule holds it to;
/// * `number_format` (ADR-0101 §4, S4): `_php_math_number_format_ex` renders with
///   `%.*F`, whose decimal point is a literal `.` (`xbuf_format_converter` in
///   `main/spprintf.c` takes `LCONV_DECIMAL_POINT` for `f` alone), splits at either
///   `.` or `,`, and takes the separators from its own arguments; its one C `isdigit`
///   tests the first character of the rendering, a set C fixes in every locale.
///   Witnessed on 8.1 and 8.5, `C` against `de_DE.UTF-8`, over values, precisions and
///   separators. It reads no setting, so it is certified here rather than coloured,
///   and its `string` separators are the reach the call-site rule holds it to.
///
/// Deliberately absent: `htmlspecialchars` (`default_charset`) and the `mb_*` family
/// (`mbstring` ini) read the encoding cell and carry its read row (ADR-0101 S6d). `strtok` keeps
/// its position in interpreter state. `vsprintf` and `sprintf` read `LC_NUMERIC`'s decimal
/// point under `%f`, `%g` and `%G` (issue #991), and `basename`, `pathinfo`, `strnatcmp`,
/// `strnatcasecmp`, `substr_compare`, `parse_url`, `escapeshellarg`, `strip_tags` and the
/// `ctype_*` family consult the locale's tables or its multibyte state in php-src (S4): none of
/// them is certified pure, and each carries the locale-read row of [`effect_labels`] instead
/// (ADR-0101). `ctype_digit` and `ctype_xdigit` are on neither list: their sets are fixed by C
/// in every locale and none moved, so they read no setting that changes an answer, and no row
/// has been written for them.
const CERTIFIED_AT_CALL_SITE: &[&str] = &[
    "strcmp",
    "strncmp",
    "strcasecmp",
    "strncasecmp",
    "strspn",
    "strcspn",
    "substr_count",
    "ord",
    "chr",
    "bin2hex",
    "hex2bin",
    "dirname",
    "unpack",
    "array_search",
    "number_format",
];

/// Whether `name` is certified pure at a call site that rules out its
/// reaching arguments (case-insensitive): the string family, whose own
/// effects are certified but whose `string` parameters run an object's
/// `__toString` under coercive typing (issue #856). It is not on
/// [`effect_labels`], so no pass reads it as a known builtin; the effects pass
/// asks this of a call it could not otherwise resolve, then holds the call to
/// [`arg_reach`](crate::arg_reach).
#[must_use]
pub fn certified_at_call_site(name: &str) -> bool {
    CERTIFIED_AT_CALL_SITE.iter().any(|&f| name.eq_ignore_ascii_case(f))
}

/// Whether a call to the builtin `name` passing exactly `positional`
/// positional arguments is **certified pure** although the name's
/// argument-blind row is uncatalogued (issue #851).
///
/// `array_keys` is the one such name. With one argument it copies the
/// array's keys. Given a `$filter_value`, it compares that value loosely with
/// every element, and comparing an object with a string runs the object's
/// `__toString`, so [`effect_labels`] keeps the upper bound, which is
/// unknown. The caller holds the call to its positional argument list: a
/// named or spread list, or a use as a callback, has no arity to read and
/// keeps the `…?`.
#[must_use]
pub fn pure_at_arity(name: &str, positional: usize) -> bool {
    positional == 1 && name.eq_ignore_ascii_case("array_keys")
}

/// The **narrowed** effect labels a dumper earns at a call site that proves
/// **return-mode** (issue #352), or `None` — the caller then keeps
/// [`effect_labels`]' arg-blind `io.output.buffer`.
///
/// `print_r` and `var_export` take a second argument that, when true, makes them
/// build the rendering and hand it back instead of writing it: nothing reaches
/// the output channel, and what is left is pure. `return_mode` is that argument
/// as a call site *proved* it — a written `true`, never a dataflow guess (the
/// same syntactic bar [`narrowed_stream_labels`] holds its targets to), so an
/// omitted argument, a variable, and a written `false` all answer `None` and the
/// arg-blind row stands.
///
/// # What it declines
///
/// `var_dump` has no return-mode parameter at all — it always writes, and a
/// second argument to it is just another value to dump. `printf`/`vprintf`
/// return a *length* rather than the rendered string and write either way.
/// `flush`/`ob_flush` take no such argument. Every one of them keeps the row.
#[must_use]
pub fn narrowed_output_labels(name: &str, return_mode: bool) -> Option<&'static [&'static str]> {
    // The flag leads: nearly every call to these names omits it, and that call
    // answers before paying for a lowercase copy of the name.
    if !return_mode {
        return None;
    }
    match name.to_ascii_lowercase().as_str() {
        // The rendering still reads the precision cell (ADR-0101 §3.15), which the call site
        // decides by the value it shows.
        "print_r" | "var_export" => Some(&["reads-global.precision"]),
        _ => None,
    }
}

/// The **narrowed** labels of a `setlocale` call that proves what it does to the cell, or
/// `None`: the caller keeps [`effect_labels`]' row, which is the locale write beside a coarse
/// `reads-global` (ADR-0101).
///
/// `setlocale($category, $locales)` takes the locale's name from the environment block only
/// when it is `''` or `null` (`putenv("LC_ALL=fr_FR.…"); setlocale(LC_ALL, "")` answers
/// `fr_FR`), so a call whose **only** locale is a written, non-empty string literal reads
/// none, and is the locale write alone. `positional` is the call's argument count, which must
/// be exactly two: a third argument is a fallback locale tried when the first fails, and it
/// may be `''`. The name is the literal up to its first NUL byte, as C reads it, so `"C\0x"`
/// is `C` and `"\0C"` is `''`.
///
/// The exact string `"0"` is the **query form** (ADR-0101 D6): `try_setlocale_str` compares
/// the whole string with `"0"` and passes `NULL` to the C `setlocale`, which answers the
/// current locale and changes nothing, so the call is the locale read alone. The test is on
/// the whole string and not on what C would read: `"0\0x"` is not the query (witnessed: it
/// answers `false` where `'0'` answers the locale), it asks C for a locale named `0`, and
/// keeps the row. An array of locales, an integer `0`, a variable and a constant fetch are not
/// read here and keep the row.
#[must_use]
pub fn narrowed_setlocale_labels(
    name: &str,
    locale: &str,
    positional: usize,
) -> Option<&'static [&'static str]> {
    if positional != 2 || !name.eq_ignore_ascii_case("setlocale") {
        return None;
    }
    if locale == "0" {
        return Some(&["reads-global.locale"]);
    }
    // C reads the name up to its first NUL, so `"\0C"` is `''` (the environment) and `"0\0x"`
    // is a locale named `0`.
    match locale.split('\0').next().unwrap_or_default() {
        "" | "0" => None,
        _ => Some(&["writes-global.locale"]),
    }
}

/// A call argument a **call site** proved constant (issue #318) — the evidence
/// [`narrowed_stream_labels`] narrows a wrapper-capable row on. Both forms are
/// *syntactic* proof, never dataflow: a variable or interpolated string is no
/// target, so the caller keeps the `io` default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StreamTarget<'a> {
    /// A quoted string literal with no interpolation, by its decoded value.
    Literal(&'a str),
    /// A bare constant fetch, by its unqualified spelling (`STDOUT`, `STDERR`,
    /// `STDIN`) — the only open-stream *resource* spelling a structural scan
    /// can read.
    Constant(&'a str),
}

/// The **narrowed** effect labels a wrapper-capable stream call earns at a call
/// site that proves its target (issue #318), or `None` — the caller then keeps
/// [`effect_labels`]' sound `io` default. Costs no precision on ordinary code:
/// a constant target reaches exactly one channel
/// (`file_get_contents('/etc/hosts')` is `io.files.read`, `file_get_contents('https://…')`
/// is `io.network.http`).
///
/// `first`/`second` are the call's first two positional arguments in
/// proven-constant form; the second's meaning is the row's business (`fopen`'s
/// mode string, `copy`/`rename`'s destination). Each target reads through
/// **its own role's** direction: `copy('/a', '/b')` earns
/// `["io.files.read", "io.files.write"]`; `rename` writes on both sides.
///
/// # The scheme table
///
/// | target | narrowed to |
/// | --- | --- |
/// | no scheme (a plain path), `file://`, `zlib://`, `phar://`, `glob://`, `compress.*://`, `php://temp` | that target's own `io.files.*` direction (`fopen` composes it from a literal mode) |
/// | `http://`, `https://` | `io.network.http` |
/// | `ftp://`, `ftps://`, `ssh2.*://`, `tcp://`, `udp://`, `ssl://`, `tls://` | `io.network` |
/// | `unix://`, `udg://` | `io.process.ipc` |
/// | `expect://` | `io.process` |
/// | `php://output` | `io.output.buffer` |
/// | `php://stdout` / `php://stderr` | `io.output.stdout` / `io.output.stderr` |
/// | `php://input` / `php://stdin` | `io.input` |
/// | `php://memory`, `data://` | the empty row: the stream is the process's own memory |
/// | `php://filter/…/resource=<target>` | the trailing target, resolved **one** step |
/// | `STDIN` / `STDOUT` / `STDERR` (a resource row) | `io.input` / `io.output.stdout` / `io.output.stderr` |
/// | anything else (`php://fd/3`, an unknown or userland scheme) | `None` — the `io` default stands |
///
/// A `php://` special stream names a *channel*, not a call direction (a write
/// and a hypothetical read of the same target both color `io.output.stdout`);
/// the stat-and-unlink rows decline the whole `php://` column since they open
/// no stream.
///
/// # What it declines
///
/// A userland wrapper is an unknown scheme → `None` (ruling D-W1; nothing here
/// reads the registration); `copy`/`rename` need **both** sides constant (an
/// unprovable side's `io` default unions to `io` — no narrowing); a `php://`
/// target on a stat-and-unlink row, same reason as above; and a form mismatch
/// (a path row handed a constant, a resource row handed a string literal).
#[must_use]
pub fn narrowed_stream_labels(
    name: &str,
    first: Option<StreamTarget<'_>>,
    second: Option<StreamTarget<'_>>,
) -> Option<Vec<&'static str>> {
    // The target leads: a call with no constant first argument (the common
    // case) answers before paying for a lowercase copy of the name.
    let first = first?;
    let row = stream_row(&name.to_ascii_lowercase())?;
    let mut labels = target_labels(row, row.direction, first, second)?;
    // A second target narrows through **its own** role's direction: `copy`
    // reads its source and writes its destination, so both sides can differ.
    if let SecondArg::Target(direction) = row.second {
        for label in target_labels(row, direction, second?, None)? {
            if !labels.contains(&label) {
                labels.push(label);
            }
        }
    }
    // The read-and-relay pair: narrowing restores the output component the `io`
    // default folded away (`ob_start()` + `readfile()` is a documented capture
    // pattern, ADR-0083).
    if row.relays_to_output && !labels.contains(&"io.output.buffer") {
        labels.push("io.output.buffer");
    }
    Some(labels)
}

/// What a proven target *means* for the wrapper-capable function that takes it —
/// one row of [`narrowed_stream_labels`]' table.
#[derive(Debug, Clone, Copy)]
struct StreamRow {
    /// The form argument 0 must have for this row to narrow at all.
    form: TargetForm,
    /// The `io.files.*` label argument 0 earns when its target has no scheme (or a
    /// filesystem-family one).
    direction: FsDirection,
    /// What argument 1 is.
    second: SecondArg,
    /// Whether the call also relays what it moves to the output channel
    /// (`readfile`, `fpassthru`).
    relays_to_output: bool,
    /// Whether a `php://` pseudo-stream is a meaningful target for this row. The
    /// stat-and-unlink family opens no stream, so those rows decline it.
    php_streams: bool,
}

/// Which argument form carries the stream target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TargetForm {
    /// A path or URL string: `file_get_contents($path)`, `fopen($path, $mode)`.
    Path,
    /// An already-open stream resource, provable only as one of PHP's three
    /// predefined CLI constants: `fwrite($handle, …)`.
    Resource,
}

/// The filesystem direction one target of a row takes when it is an ordinary
/// file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FsDirection {
    Read,
    Write,
    /// `fopen`: composed from the mode string when that is a literal too, and
    /// the parent `io.files` when it is not.
    FromMode,
}

/// What argument 1 of a row is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SecondArg {
    /// Nothing this table reads: a length, a flags int, a sort order, a mtime.
    Ignored,
    /// `fopen`'s mode string, which composes argument 0's direction.
    Mode,
    /// A **second target**, narrowed through the direction its own role names —
    /// `copy($from, $to)` reads the first and writes the second.
    Target(FsDirection),
}

/// The [`StreamRow`] for a wrapper-capable builtin, `None` for every other name.
fn stream_row(name_lc: &str) -> Option<StreamRow> {
    use FsDirection::{FromMode, Read, Write};
    use TargetForm::{Path, Resource};
    let row = |form, direction, second, relays_to_output, php_streams| StreamRow {
        form,
        direction,
        second,
        relays_to_output,
        php_streams,
    };
    let simple = |form, direction| row(form, direction, SecondArg::Ignored, false, true);
    match name_lc {
        "file_get_contents" => Some(simple(Path, Read)),
        "file_put_contents" => Some(simple(Path, Write)),
        // Reads a path and relays it to the output channel.
        "readfile" => Some(row(Path, Read, SecondArg::Ignored, true, true)),
        // `fopen($path, $mode)` — the one row whose second argument is a mode.
        "fopen" => Some(row(Path, FromMode, SecondArg::Mode, false, true)),
        // `copy($from, $to)` reads the source and writes the destination — a
        // proven pair earns both labels, which no single-direction union could.
        "copy" => Some(row(Path, Read, SecondArg::Target(Write), false, true)),
        // `rename` moves a directory entry: both sides are metadata writes.
        "rename" => Some(row(Path, Write, SecondArg::Target(Write), false, true)),
        "fread" | "fgets" => Some(simple(Resource, Read)),
        "fwrite" | "fputs" => Some(simple(Resource, Write)),
        // Reads a resource and relays it to the output channel.
        "fpassthru" => Some(row(Resource, Read, SecondArg::Ignored, true, true)),
        // Stat-and-unlink family: wrapper-capable too (`unlink`/`mkdir` go over
        // `ssh2.sftp://`), but open no stream, so `php://` targets don't apply.
        "unlink" | "mkdir" | "rmdir" | "touch" => {
            Some(row(Path, Write, SecondArg::Ignored, false, false))
        }
        "scandir" | "file_exists" | "is_file" | "is_dir" => {
            Some(row(Path, Read, SecondArg::Ignored, false, false))
        }
        _ => None,
    }
}

/// The labels one proven target earns under `row`, read through `direction` —
/// which is the row's own for argument 0 and the second target's role for
/// argument 1. `mode` is argument 1 where a [`FsDirection::FromMode`] target
/// reads it.
fn target_labels(
    row: StreamRow,
    direction: FsDirection,
    target: StreamTarget<'_>,
    mode: Option<StreamTarget<'_>>,
) -> Option<Vec<&'static str>> {
    match (row.form, target) {
        (TargetForm::Path, StreamTarget::Literal(s)) => path_labels(s, row, direction, mode, true),
        (TargetForm::Resource, StreamTarget::Constant(c)) => constant_labels(c),
        _ => None,
    }
}

/// The channel one of PHP's three predefined stream constants names. Matched
/// case-**sensitively**: PHP constant names are.
fn constant_labels(name: &str) -> Option<Vec<&'static str>> {
    match name {
        "STDIN" => Some(vec!["io.input"]),
        "STDOUT" => Some(vec!["io.output.stdout"]),
        "STDERR" => Some(vec!["io.output.stderr"]),
        _ => None,
    }
}

/// The labels a literal path or URL earns under `row`. `allow_filter` is the
/// one-step recursion budget `php://filter/…/resource=` spends: a filter naming
/// another filter proves nothing and stops at `None`.
fn path_labels(
    target: &str,
    row: StreamRow,
    direction: FsDirection,
    mode: Option<StreamTarget<'_>>,
    allow_filter: bool,
) -> Option<Vec<&'static str>> {
    let Some(scheme) = scheme_of(target) else {
        return Some(fs_labels(direction, mode));
    };
    let scheme = scheme.to_ascii_lowercase();
    match scheme.as_str() {
        "http" | "https" => Some(vec!["io.network.http"]),
        "ftp" | "ftps" | "tcp" | "udp" | "ssl" | "tls" => Some(vec!["io.network"]),
        // Filesystem (`unix://`) / abstract (`udg://`) domain sockets are
        // cross-process state: `io.process.ipc`, NOT `io.network`.
        "unix" | "udg" => Some(vec!["io.process.ipc"]),
        "expect" => Some(vec!["io.process"]),
        // A `data:` URI is its own content — nothing read from anywhere.
        "data" => Some(Vec::new()),
        "file" | "zlib" | "phar" | "glob" => Some(fs_labels(direction, mode)),
        "php" => php_labels(target, row, direction, mode, allow_filter),
        _ if scheme.starts_with("ssh2.") => Some(vec!["io.network"]),
        _ if scheme.starts_with("compress.") => Some(fs_labels(direction, mode)),
        // Unknown scheme, registered userland ones included (D-W1): no narrowing.
        _ => None,
    }
}

/// The labels a `php://` pseudo-stream earns. `target` is the whole literal, so
/// the `resource=` tail keeps its own casing for the recursion.
fn php_labels(
    target: &str,
    row: StreamRow,
    direction: FsDirection,
    mode: Option<StreamTarget<'_>>,
    allow_filter: bool,
) -> Option<Vec<&'static str>> {
    if !row.php_streams {
        return None;
    }
    let rest = target.get("php://".len()..)?;
    let rest_lc = rest.to_ascii_lowercase();
    match rest_lc.as_str() {
        "output" => return Some(vec!["io.output.buffer"]),
        "stdout" => return Some(vec!["io.output.stdout"]),
        "stderr" => return Some(vec!["io.output.stderr"]),
        // Two spellings of the script's inbound stream (ADR-0083).
        "input" | "stdin" => return Some(vec!["io.input"]),
        // A buffer in the process's own memory, gone with the handle: nothing to name.
        "memory" => return Some(Vec::new()),
        _ => {}
    }
    // `php://temp` spills to a temporary file past its memory threshold.
    if rest_lc == "temp" || rest_lc.starts_with("temp/") {
        return Some(fs_labels(direction, mode));
    }
    if rest_lc.starts_with("filter/") {
        if !allow_filter {
            return None;
        }
        // php-src reads the filter spec up to the first `/resource=` and takes
        // everything after it as the stream actually opened; the filters
        // themselves are transforms, not channels.
        let inner = rest.split_once("/resource=")?.1;
        return path_labels(inner, row, direction, mode, false);
    }
    // `php://fd/3` and anything else: the target is a number this table cannot
    // resolve to a channel.
    None
}

/// The filesystem label a target earns, in the direction its role names, when it
/// is an ordinary file.
fn fs_labels(direction: FsDirection, mode: Option<StreamTarget<'_>>) -> Vec<&'static str> {
    match direction {
        FsDirection::Read => vec!["io.files.read"],
        FsDirection::Write => vec!["io.files.write"],
        FsDirection::FromMode => match mode {
            Some(StreamTarget::Literal(m)) => mode_labels(m),
            // An unprovable mode leaves the direction unknown — the parent
            // `io.files`, which is exactly what the row said before issue #318.
            _ => vec!["io.files"],
        },
    }
}

/// `fopen`'s mode string, read for its direction: `r` reads, `w`/`a`/`x`/`c`
/// write, and a `+` anywhere opens both, which is the parent `io.files`. The
/// `b`/`t`/`e` suffixes decide line endings and `close-on-exec`, not direction.
/// Modes are lowercase in PHP; anything else is not a mode and stays `io.files`.
fn mode_labels(mode: &str) -> Vec<&'static str> {
    if mode.contains('+') {
        return vec!["io.files"];
    }
    match mode.as_bytes().first() {
        Some(b'r') => vec!["io.files.read"],
        Some(b'w' | b'a' | b'x' | b'c') => vec!["io.files.write"],
        _ => vec!["io.files"],
    }
}

/// The wrapper scheme of a target string — the `scheme` of `scheme://rest` —
/// `None` when the string is a plain path.
///
/// Deliberately strict about the shape: the scheme must be an RFC-3986-flavored
/// name (ASCII alphanumerics plus `+`, `-`, `.`, first character a letter), so a
/// path that merely *contains* `://` (`/var/log/http://weird`) is a path, and a
/// Windows drive letter (`C:\dir`) never looks like a scheme at all.
fn scheme_of(target: &str) -> Option<&str> {
    let (scheme, _) = target.split_once("://")?;
    let mut chars = scheme.chars();
    if !chars.next()?.is_ascii_alphabetic() {
        return None;
    }
    chars
        .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.')
        .then_some(scheme)
}

/// **Method-shaped effect rows**: the effect labels of a call to `method` on an
/// instance of the *builtin* class `class`, or `None` for uncatalogued. The
/// class-world twin of [`effect_labels`], same three-valued contract. Both
/// keys match case-insensitively, so `new pdo(...)->QUERY()` is `PDO::query`.
///
/// The key is the **global** class name, no namespace — a consumer must
/// resolve the receiver to an FQN first, so a namespaced `App\PDO` never
/// collides with the engine's `PDO`; a project-defined class shadows this
/// table entirely.
///
/// # Membership (issue #67)
///
/// Rows cover `PDO`/`PDOStatement` with coarse label `io.db`. Runtime
/// configuration controls whether emulated `prepare` contacts the server, so
/// `prepare` takes the argument-insensitive upper bound.
///
/// Two rows exist for what they register, not for what they do themselves
/// (issue #870). `PDO::setAttribute` is `io.db` like its siblings: a driver
/// attribute can be a statement sent to the server (`ATTR_AUTOCOMMIT` on a
/// driver that implements it that way), so it takes the upper bound as
/// `prepare` does. `PDOStatement::setFetchMode` stores a mode, a class name
/// or an object on the statement, which the next fetch observes: a write to the
/// receiver's own state, `writes-this` (ADR-0107 S3). Both are held to a reach row
/// ([`method_arg_reach`](crate::method_arg_reach)) that charges the class or
/// object they register, because the later `fetch` and `fetchAll` are attributed
/// to the registration (ADR-0099 §4.5) and carry no reach of their own for it.
///
/// `__construct` rows (issue #804) are what `new C(...)` and a subclass's
/// `parent::__construct(...)` run. `new PDO(...)` connects (`io.db`), and
/// `new DateTime(...)` reads the default zone unless a `DateTimeZone` is passed
/// or its string names a zone and every field, and the clock unless the string
/// fills every field, so its row is `{reads-global.timezone,
/// nondeterministic.time}` as the upper bound the call site narrows (ADR-0101 §3.17,
/// [`date_method_gate`](crate::date_method_gate)). Every engine `Throwable`'s
/// constructor only stores its arguments, and so does each constructor of the
/// catalogued-pure containers here; `stdClass` has none. Any other engine
/// class stays uncatalogued.
///
/// The static `createFromFormat` factories (issue #848) take the constructors'
/// row: a field the format leaves out is filled from the current time, unless
/// the format resets it with `!` or `|`. The
/// factories that copy an existing value (`createFromImmutable`,
/// `createFromMutable`, `createFromInterface`) read no clock and no zone, and
/// are pure.
///
/// The `Throwable` accessors (`getMessage`, `getCode`, `getFile`, `getLine`,
/// `getPrevious`, `getTrace`, `getTraceAsString`, issue #847) read what the
/// constructor stored, so they are pure on every engine `Throwable`. They are
/// also final, which lets a call through a project subclass reach the row
/// ([`final_method_effect_labels`]).
#[must_use]
pub fn method_effect_labels(class: &str, method: &str) -> Option<&'static [&'static str]> {
    const EMPTY: &[&str] = &[];
    const IO_DB: &[&str] = &["io.db"];
    const TIMEZONE_READ_CLOCK: &[&str] = &["reads-global.timezone", "nondeterministic.time"];
    const WRITES_THIS: &[&str] = &["writes-this"];

    match (class.to_ascii_lowercase().as_str(), method.to_ascii_lowercase().as_str()) {
        ("pdo", "query" | "exec" | "prepare" | "__construct" | "setattribute") => Some(IO_DB),
        ("pdostatement", "execute" | "fetch" | "fetchall") => Some(IO_DB),
        ("pdostatement", "setfetchmode") => Some(WRITES_THIS),
        ("datetime" | "datetimeimmutable", "__construct" | "createfromformat") => {
            Some(TIMEZONE_READ_CLOCK)
        }
        ("datetime", "createfromimmutable" | "createfrominterface")
        | ("datetimeimmutable", "createfrommutable" | "createfrominterface") => Some(EMPTY),
        // The readers and setters of a built value (ADR-0101 §3.20): a value always holds the zone
        // its constructor gave it, and these read that zone and the value's own fields. They never
        // read the default zone or the clock, witnessed with a fixed value under two default zones
        // and two faked clocks, and `setTimezone` takes its zone as an argument. `modify` is no row
        // (ADR-0101 §3.20): on PHP below 8.3 a garbage modifier is an `E_WARNING` a user error handler
        // receives, so the floor decides the reach and no per-file fact can. The setters' float
        // arguments raise an `E_DEPRECATED` the same way, and stay rowed as the accepted residue of
        // §3.20. The methods are not final, so a bound receiver gets no answer from the
        // final-method lookup (the engine's open arm).
        ("datetime" | "datetimeimmutable", "format" | "gettimestamp" | "gettimezone" | "getoffset"
        | "settimestamp" | "settime" | "setdate" | "setisodate" | "settimezone") => Some(EMPTY),
        // `createFromTimestamp` builds a value in UTC from its argument (PHP 8.4+), witnessed
        // under both default zones and both clocks.
        ("datetime", "createfromtimestamp") => Some(EMPTY),
        // The zone object: its constructor reads the bundled zone database and nothing ambient, and
        // `getName` and `getOffset` answer from the object (ADR-0101 §3.20). A bad name throws, which
        // the throw table does not state.
        ("datetimezone", "__construct" | "getname" | "getoffset") => Some(EMPTY),
        (
            "stdclass" | "arrayobject" | "arrayiterator" | "spldoublylinkedlist" | "splstack"
            | "splqueue" | "splobjectstorage" | "splfixedarray" | "splpriorityqueue"
            | "splminheap" | "splmaxheap" | "weakmap" | "dateinterval",
            "__construct",
        ) => Some(EMPTY),
        (_, "__construct") if is_builtin_throwable(class) => Some(EMPTY),
        (_, m) if THROWABLE_ACCESSORS.contains(&m) && is_builtin_throwable(class) => Some(EMPTY),
        _ => None,
    }
}

/// The `Throwable` accessors, lowercased (issue #847). Each is `final` on
/// `Exception` and on `Error`. `__toString` is not, and a subclass may
/// override it, so it is not here and has no row.
pub(crate) const THROWABLE_ACCESSORS: [&str; 7] =
    ["getmessage", "getcode", "getfile", "getline", "getprevious", "gettrace", "gettraceasstring"];

/// [`method_effect_labels`] for a receiver that names only a **bound** on its
/// runtime class, such as `$this` or a parameter declared `Throwable`, where a
/// subclass the catalog never saw may stand in (issue #847). A row answers
/// here only when no subclass can replace the method, because the engine
/// declares it `final` and every subclass, a project one included, runs the
/// engine's body. `None` for any other method, with or without a row.
///
/// The members are the `Throwable` accessors [`method_effect_labels`] lists,
/// on every engine `Throwable`. `__toString` is not final, so it is not one.
/// The interface counts as well: PHP refuses a class that implements
/// `Throwable` without extending `Exception` or `Error`, and the mined
/// hierarchy has no engine class that does either.
#[must_use]
pub fn final_method_effect_labels(class: &str, method: &str) -> Option<&'static [&'static str]> {
    let accessor = THROWABLE_ACCESSORS.contains(&method.to_ascii_lowercase().as_str());
    if accessor && is_builtin_throwable(class) { method_effect_labels(class, method) } else { None }
}

/// Whether `class` is an engine class (an FQN: `Random\RandomException` counts, a
/// namespace the project made up does not) whose ancestry in the mined hierarchy
/// reaches `Throwable`.
pub(crate) fn is_builtin_throwable(class: &str) -> bool {
    let mut pending = vec![class];
    let mut seen: Vec<String> = Vec::new();
    while let Some(c) = pending.pop() {
        if c.eq_ignore_ascii_case("throwable") {
            return true;
        }
        let key = c.to_ascii_lowercase();
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        pending.extend(crate::builtin_class_supers(c).unwrap_or_default());
    }
    false
}

/// Whether the engine class `class` (case-insensitive) is one whose
/// constructor takes every argument by value, so that `new` or
/// `parent::__construct()` reaching it rebinds no variable (issue #856).
///
/// Two sets answer for it, both checked with `ReflectionParameter::isPassedByReference`
/// on PHP 8.5.11: the engine's Throwables (60 internal classes implement
/// `Throwable`, and no parameter of any of their constructors is by
/// reference), and the classes whose constructor has a
/// [`method_arg_reach`](crate::method_arg_reach) row (`PDO`, `DateTime`,
/// `ArrayObject` and the rest of that table). Any other engine class answers
/// `false`, which keeps the variables it is handed unproven.
#[must_use]
pub fn engine_constructor_by_value(class: &str) -> bool {
    is_builtin_throwable(class) || crate::method_arg_reach(class, "__construct").is_some()
}

/// Whether the engine method `class::method` is known to take every argument by value: it
/// has a mined argument row, or the pinned engine declares it (it has a row in
/// [`crate::declared_method_return`]'s table) and no parameter of it is a reference. An
/// override below the class cannot change that, so the answer holds for a subclass too.
///
/// The exceptions are reflection's answer over every key of that table on PHP 8.6. A
/// method the table lacks answers `false`: the engine may not have it at all, and a
/// subclass that adds it may take a reference.
#[must_use]
pub fn engine_method_by_value(class: &str, method: &str) -> bool {
    const BY_REFERENCE: &[&str] = &[
        "collator::asort",
        "collator::sort",
        "collator::sortwithsortkeys",
        "ffi::addr",
        "ffi::alignof",
        "ffi::cast",
        "ffi::memcmp",
        "ffi::sizeof",
        "ffi::string",
        "ffi::typeof",
        "intldateformatter::localtime",
        "intldateformatter::parse",
        "mysqli::poll",
        "mysqli_stmt::bind_param",
        "mysqli_stmt::bind_result",
        "numberformatter::parse",
        "numberformatter::parsecurrency",
        "pdostatement::bindcolumn",
        "pdostatement::bindparam",
        "php_user_filter::filter",
        "splfileobject::flock",
        "spoofchecker::areconfusable",
        "spoofchecker::issuspicious",
        "sqlite3stmt::bindparam",
        "ziparchive::getexternalattributesindex",
        "ziparchive::getexternalattributesname",
    ];
    let class = class.trim_start_matches('\\');
    let key = format!("{class}::{method}").to_ascii_lowercase();
    crate::method_arg_reach(class, method).is_some()
        || crate::declared_method_return(class, method).is_some()
            && !BY_REFERENCE.contains(&key.as_str())
}

/// The position of an `array` parameter whose **values are callables**, or
/// `None` (issue #382).
///
/// The last callback shape no mechanical source can see. `preg_replace_callback_array`
/// takes `[pattern => callback, …]` at position 0: arginfo says `array` and
/// stops, because "array of callables" is not a type PHP declares. The
/// `callable` column cannot see it, `invocation_shape` names a positional
/// argument and these are array *values*, and the untyped-variadic-tail rule
/// does not apply because the parameter is neither untyped nor variadic.
///
/// So this is **curated on purpose**, and the curation is the claim: a row says
/// the engine reaches into that array and calls what it finds. The fold seam
/// refuses to fold a call that puts anything in it, which is the same posture
/// the other two shapes get — the difference is only where the knowledge comes
/// from.
///
/// One row today. A second belongs here the moment a builtin is found that
/// invokes array values, and finding one is a reading exercise, not a query:
/// nothing in a signature distinguishes `[$k => $callback]` from `[$k => $v]`.
#[must_use]
pub fn callables_in_array_param(name: &str) -> Option<usize> {
    match name.to_ascii_lowercase().as_str() {
        // `preg_replace_callback_array([$pattern => $callback, …], $subject)`.
        "preg_replace_callback_array" => Some(0),
        _ => None,
    }
}

/// Whether a foldable name's **untyped variadic tail carries data** rather than
/// a callee (issue #382).
///
/// 33 builtins declare a `mixed ...$rest`, and the declared type says nothing
/// about what goes in it. The `array_udiff`/`array_uintersect` family puts its
/// **comparator** there — a callable the engine invokes, invisible to
/// [`param_facts`]'s `callable` column because nothing declares it callable and
/// invisible to [`invocation_shape`] because that table names one fixed index.
/// It is the one callback shape neither table can express, and the fold seam
/// refuses an argument in such a tail unless the name is listed here.
///
/// A row is an argument, not a note: it says the tail is values, and it has to
/// be true for every call, since the seam consults the name and not the site.
///
/// The list is deliberately short. A name that merely *looks* safe does not
/// belong — `array_multisort` takes sort flags AND arrays by reference in the
/// same tail, `call_user_func` takes the callee's own arguments after a callee.
/// Both are excluded by other rules already; neither needs to be argued here,
/// and arguing one would be claiming something about a name the seam never
/// reaches.
///
/// [`param_facts`]: crate::param_facts
/// [`invocation_shape`]: crate::invocation_shape
#[must_use]
pub fn variadic_tail_is_data(name: &str) -> bool {
    match name.to_ascii_lowercase().as_str() {
        // `sprintf`/`printf`'s tail is rendered BY the format string. Each value
        // is cast and substituted; nothing in it is called. (`sprintf` is
        // `REFUSED` for the machine word, not for this, so it folds on a 64-bit
        // engine and the gate has to let it.)
        "sprintf" | "printf" | "vsprintf" | "vprintf" => true,
        _ => false,
    }
}

/// The **Deferred `mixed` callbacks** (issue #705): a builtin that stores a
/// userland callable for later invocation and declares that parameter `mixed`,
/// with no [`invocation_shape`] row to say so.
///
/// The four mechanical routes below see a callback because something in the
/// signature or a curated table points at it. These three are the residue: the
/// engine reads `ob_start($cb)`, `pcntl_signal(SIGINT, $h)` and `assert($x)`
/// under `assert.callback` as callee names, and arginfo says `mixed` — the same
/// word it says for an ordinary value. `register_shutdown_function` is the same
/// family and is caught, only because someone rowed it in `invocation_shape`
/// for the effects pass. That inconsistency is what this row set removes.
///
/// **Not rowed in [`invocation_shape`] instead**, though the issue offers that:
/// a row there joins the callback's effects and throws into the caller's, which
/// is a claim about the *effect* lane that nobody has measured for these three.
/// A carrier row claims only what is being claimed here — the position hands a
/// name to the engine — so it is the smaller edit and the honest one.
///
/// `assert`'s position is the **assertion** itself, not the description.
/// `assert.callback` names the handler in `php.ini` rather than at the call, so
/// no position carries it; what position 0 carries is the expression whose
/// failure runs that handler, and a fold of `assert(…)` is what would run it.
///
/// [`invocation_shape`]: crate::invocation_shape
fn deferred_mixed_callback(name: &str) -> Option<usize> {
    match name.to_ascii_lowercase().as_str() {
        // `ob_start(mixed $callback = null, int $chunk_size = 0, int $flags = …)`.
        "ob_start" => Some(0),
        // `pcntl_signal(int $signal, mixed $handler, bool $restart_syscalls = true)`.
        "pcntl_signal" => Some(1),
        // `assert(mixed $assertion, Throwable|string|null $description = null)`.
        "assert" => Some(0),
        _ => None,
    }
}

/// Which shape a callback arrives in at a parameter position — the vocabulary a
/// decline reason names the carrying position with (issue #382).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CarrierShape {
    /// The engine's own arginfo declares the parameter `callable`
    /// ([`param_facts`]'s `callable` column).
    ///
    /// [`param_facts`]: crate::param_facts
    Declared,
    /// The curated [`invocation_shape`] table rows the position as the one the
    /// builtin invokes.
    ///
    /// [`invocation_shape`]: crate::invocation_shape
    Invoked,
    /// A `mixed`-typed parameter the engine calls later — `ob_start`,
    /// `pcntl_signal` and `assert`, curated because nothing in the signature
    /// distinguishes such a parameter from an ordinary value (issue #705).
    DeferredMixed,
    /// An untyped variadic tail the catalog does not argue carries data: the
    /// `array_udiff`/`array_uintersect` comparator's hiding place.
    UndeclaredTail,
    /// An `array` parameter whose VALUES the engine calls
    /// ([`callables_in_array_param`]).
    InsideArray,
}

impl CarrierShape {
    /// A stable spelling for a decline reason. Present tense, because each says
    /// what the ENGINE does with the position rather than what a table records.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Declared => "declared callable",
            Self::Invoked => "invoked callback",
            Self::DeferredMixed => "deferred callback typed mixed",
            Self::UndeclaredTail => "undeclared variadic tail",
            Self::InsideArray => "array of callables",
        }
    }
}

/// One position of a builtin that can carry a userland callee, and how it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallbackCarrier {
    /// The 0-based parameter position.
    pub position: usize,
    /// Which of the five routes puts a callee there.
    pub shape: CarrierShape,
}

impl CallbackCarrier {
    /// The carrying position in words, for a decline reason.
    ///
    /// Names the parameter the way the engine does where the mined row has a
    /// name for it (`$callback`), since a bare index is the one thing a reader
    /// cannot check against the manual.
    #[must_use]
    pub fn describe(self, name: &str) -> String {
        let named = crate::param_facts(name)
            .and_then(|f| f.param_names.get(self.position).copied())
            .map_or_else(String::new, |p| format!(" (${p})"));
        format!(
            "{name} carries a callee at parameter {}{named}: {}",
            self.position,
            self.shape.as_str()
        )
    }
}

/// Every position of `name` that can carry a userland callee — the **one**
/// carrier rule, shared by the two consumers that used to derive it separately
/// (issue #382).
///
/// # Why one predicate and not two
///
/// The by-value lane asks it because a callback's own body may reach a caller
/// local through `global`, which is ADR-0070 §2.3's sideways route; the fold
/// seam asks it because the analysed source names a function and the seam hands
/// that name to a real PHP process, which calls it (ADR-0066's 2026-08-16
/// amendment: `array_filter(["a", "b"], "var_dump")` put the callback's output
/// on stdout ahead of the JSON-RPC reply and desynced the stream).
///
/// Two different hazards, one question — *can a callee arrive here* — and until
/// this function existed each consumer answered it with its own copy of the
/// rule. The copies had already drifted: the fold seam's copy knew nothing it
/// should not, and the by-value copy certified `ob_start` and `pcntl_signal` as
/// all-by-value while refusing `register_shutdown_function`, the same family
/// (issue #705). A drift like that is invisible by construction — each copy is
/// correct about what it can see — so the fix is that there is one copy.
///
/// # The five routes
///
/// Sound, not complete, and each route is a different *kind* of knowledge:
///
/// * [`CarrierShape::Declared`] — the engine's arginfo (mined, mechanical);
/// * [`CarrierShape::Invoked`] — [`invocation_shape`] (curated for the effects
///   pass, and the one table that already existed);
/// * [`CarrierShape::DeferredMixed`] — the three-name Deferred set (curated,
///   issue #705's residue);
/// * [`CarrierShape::UndeclaredTail`] — a `mixed` variadic tail the catalog
///   does not argue carries data (positional, mechanical);
/// * [`CarrierShape::InsideArray`] — [`callables_in_array_param`] (curated;
///   nothing in a signature distinguishes `[$k => $cb]` from `[$k => $v]`).
///
/// A name with no mined row still answers from the three curated routes. That
/// is deliberate: a caller which cannot see the arginfo should not conclude the
/// name is callee-free, and the fold seam refuses an unmined name anyway.
///
/// [`invocation_shape`]: crate::invocation_shape
#[must_use]
pub fn callback_carriers(name: &str) -> CallbackCarriers {
    let facts = crate::param_facts(name);
    CallbackCarriers {
        declared: facts.map_or(&[][..], |f| f.callable),
        invoked: crate::invocation_shape(name).map(|s| s.callback_param),
        deferred_mixed: deferred_mixed_callback(name),
        // At most ONE variadic position exists in the mined table (arginfo has
        // no way to spell a second), which `a_mined_row_has_at_most_one_variadic`
        // pins — so a single position is the whole tail and not the first of
        // several.
        undeclared_tail: facts.filter(|_| !variadic_tail_is_data(name)).and_then(|f| {
            f.variadic.iter().copied().find(|&p| f.params.get(p) == Some(&"mixed"))
        }),
        inside_array: callables_in_array_param(name),
    }
}

/// What [`callback_carriers`] answers: the positions, by route.
///
/// Copy and allocation-free on purpose — [`by_value_arg`] asks this question at
/// every certified call site, and the answer is five machine words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CallbackCarriers {
    /// Positions the engine's arginfo declares `callable`.
    pub declared: &'static [usize],
    /// The [`invocation_shape`] position, when the table rows the name.
    ///
    /// [`invocation_shape`]: crate::invocation_shape
    pub invoked: Option<usize>,
    /// The `mixed`-typed deferred callback's position (issue #705).
    pub deferred_mixed: Option<usize>,
    /// An untyped variadic tail nothing argues carries data.
    pub undeclared_tail: Option<usize>,
    /// The `array` parameter whose values are callables.
    pub inside_array: Option<usize>,
}

impl CallbackCarriers {
    /// Whether no route puts a callee in this name's argument list.
    #[must_use]
    pub fn is_empty(self) -> bool {
        self.declared.is_empty()
            && self.invoked.is_none()
            && self.deferred_mixed.is_none()
            && self.undeclared_tail.is_none()
            && self.inside_array.is_none()
    }

    /// Every carrying position, ascending by route rather than by index: a
    /// consumer that reports the FIRST one reports the most mechanical answer
    /// available, which is the one a reader can check against the manual.
    ///
    /// A position may be named by two routes (`array_filter`'s 1 is declared
    /// and rowed); both are yielded, since a consumer testing the argument
    /// tests the same argument twice and a consumer reporting takes the first.
    pub fn positions(self) -> impl Iterator<Item = CallbackCarrier> {
        let carrier = |shape: CarrierShape| move |position| CallbackCarrier { position, shape };
        self.declared
            .iter()
            .copied()
            .map(carrier(CarrierShape::Declared))
            .chain(self.invoked.map(carrier(CarrierShape::Invoked)))
            .chain(self.deferred_mixed.map(carrier(CarrierShape::DeferredMixed)))
            .chain(self.undeclared_tail.map(carrier(CarrierShape::UndeclaredTail)))
            .chain(self.inside_array.map(carrier(CarrierShape::InsideArray)))
    }
}

/// Whether the builtin function `name` keeps a reference to an argument past its own
/// return (ADR-0110), so that a later call writes the caller's variable. Every other
/// builtin writes its by-reference arguments before it returns and lets them go.
///
/// Hand-kept: arginfo says that a position is by reference, never that the engine holds
/// it. The rows are the function forms of the two extensions that store a bound variable's
/// reference in a statement: `mysqli` (`mysqlnd_stmt_bind_param` and
/// `mysqlnd_stmt_bind_result`, `ext/mysqli/mysqli_api.c`) and `oci8` (its manual's bind,
/// bind-array and define calls; the extension left php-src for PECL in 8.4). Their methods,
/// and `PDOStatement`'s and `SQLite3Stmt`'s, need no row: a method with no project
/// declaration already counts as keeping what it is handed.
#[must_use]
pub fn retains_reference(name: &str) -> bool {
    const RETAINS: &[&str] = &[
        "array_walk",
        "array_walk_recursive",
        "mysqli_stmt_bind_param",
        "mysqli_stmt_bind_result",
        "oci_bind_array_by_name",
        "oci_bind_by_name",
        "oci_define_by_name",
    ];
    RETAINS.contains(&name.trim_start_matches('\\').to_ascii_lowercase().as_str())
}

/// Whether the builtin function `name` iterates a `Traversable` it is handed, and so runs
/// the body of a generator or a project `Iterator` no argument position names as a callee.
/// Transcribed from `ext/spl/spl_iterators.c`: `iterator_apply` takes a callback besides.
#[must_use]
pub fn iterates_its_argument(name: &str) -> bool {
    const ITERATES: &[&str] = &["iterator_apply", "iterator_count", "iterator_to_array"];
    ITERATES.contains(&name.trim_start_matches('\\').to_ascii_lowercase().as_str())
}

/// Whether the builtin function `name` writes through a reference one of
/// [`retains_reference`]'s functions kept: fetching a row fills the bound results, and
/// executing an Oracle statement fills its `OUT` binds.
#[must_use]
pub fn writes_retained_reference(name: &str) -> bool {
    const WRITES: &[&str] = &[
        "mysqli_stmt_fetch",
        "oci_execute",
        "oci_fetch",
        "oci_fetch_all",
        "oci_fetch_array",
        "oci_fetch_assoc",
        "oci_fetch_object",
        "oci_fetch_row",
    ];
    WRITES.contains(&name.trim_start_matches('\\').to_ascii_lowercase().as_str())
}

/// The **by-ref out-parameter rows** (ADR-0063 §2.3): 0-based positional
/// indices a builtin writes through a reference parameter.
///
/// Call-dependent, unlike unconditional [`effect_labels`]: `preg_match($p,
/// $s)` writes nothing, `preg_match($p, $s, $m)` writes `$m`. A position
/// contributes only if the call supplies it (arity leg); what it contributes
/// depends on argument `p`'s *lvalue root* (target leg, ADR-0107 S3: a
/// calling-frame binding earns nothing, `$this->p` earns `writes-this`, a by-ref
/// parameter `writes-args`, a superglobal or a static property `writes-global`,
/// and a root the scan cannot place a gap). A builtin may carry both an
/// unconditional color and an out-param row (`shuffle` is `nondeterministic.random`
/// *and* writes argument 0).
///
/// Rows are transcribed from the php-src stubs at `PINNED_PHP`, restricted to
/// **fixed positional** reference parameters — the variadic-by-ref family
/// (`sscanf`, `fscanf`, `array_multisort`) and `extract()` (writes the symbol
/// *table*, the ADR-0046 world) are deliberately absent: silence beats a wrong
/// color.
#[must_use]
pub fn out_params(name: &str) -> Option<&'static [usize]> {
    const P0: &[usize] = &[0];
    const P2: &[usize] = &[2];
    const P3: &[usize] = &[3];
    const P4: &[usize] = &[4];

    match name.to_ascii_lowercase().as_str() {
        // Array sort/rearrangement/stack-and-queue: argument 0, always by-ref.
        // `usort`/`uasort`/`uksort`/`array_walk` also compose with
        // `invocation_shape` as callback invokers.
        "sort" | "rsort" | "asort" | "arsort" | "ksort" | "krsort" | "usort" | "uasort"
        | "uksort" | "natsort" | "natcasesort" | "shuffle" | "array_splice" | "array_push"
        | "array_pop" | "array_shift" | "array_unshift" | "array_walk"
        | "array_walk_recursive" => Some(P0),
        // Internal array-pointer moves: `array|object &$array` in the stubs.
        "reset" | "end" | "next" | "prev" => Some(P0),
        "settype" => Some(P0),
        // `preg_match(..., array &$matches = null, …)` — the ADR's headline
        // case: optional, so the arity leg does real work.
        "preg_match" | "preg_match_all" => Some(P2),
        // `mb_ereg(..., &$matches = null)`: the row that lets `mb_ereg` and `mb_eregi` carry the
        // encoding read (ADR-0101 S6d) without a write to `$matches` going unnamed.
        "mb_ereg" | "mb_eregi" => Some(P2),
        "similar_text" => Some(P2),
        // `is_callable(..., string &$callable_name = null)` — the one type
        // predicate with a reference parameter (issue #559).
        "is_callable" => Some(P2),
        // `proc_open($command, array $descriptor_spec, &$pipes, …)` — the one
        // out-parameter in this table that hands back **handles** rather than a
        // value (ADR-0098 §2.2). Reflection at `PINNED_PHP` reports the
        // parameter untyped and by reference, which is the shape a `resource`
        // position has (ADR-0097 §2.5) and the reason the stubs cannot say more
        // about it than `mixed`.
        "proc_open" => Some(P2),
        "str_replace" | "str_ireplace" => Some(P3),
        "preg_replace_callback_array" => Some(P3),
        // `$count` is position **4**, not 3: the optional `$limit` sits between
        // subject and count.
        "preg_replace" | "preg_replace_callback" => Some(P4),
        _ => None,
    }
}

/// **When** a by-ref out-parameter write is proven to have happened (ADR-0077
/// §3.2) — the *written-when* witness an [`out_params`] row may carry.
///
/// Conditional on the callee's contract: `preg_match` measures (PHP 8.5.9) as
/// three outcomes, only two of which write (`1` the success shape, `0` `[]`,
/// a PCRE compile failure `false` and writes **nothing**), which is why the
/// witness names a *return value* rather than an unconditional write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WrittenWhen {
    /// The write happened on exactly the paths where the call's return value is
    /// **truthy**. Every falsy return — including one that means "the callee
    /// refused its inputs" — proves nothing about the argument.
    ReturnTruthy,
    /// The write happened on **every path the call returns on at all** — the
    /// callee has no "refused its inputs" return value, so there is no falsy
    /// branch to exclude and control reaching the next statement is itself the
    /// witness (issue #595).
    ///
    /// Strictly stronger than [`Self::ReturnTruthy`]: a truthy return is a
    /// return, so a consumer that admits the weaker witness admits this one
    /// too. The extra reach is the **statement** position, where a by-ref write
    /// is otherwise only ever forgotten.
    ///
    /// The premise is a measured grid, not a reading of the stub: the row's own
    /// doc on [`out_param_written_when`] names the pairs probed and the
    /// non-returning outcomes the witness therefore says nothing about. A pair
    /// the grid does not cover is not this witness's business — the *fact*
    /// side declines it, and the caller's invalidation stands.
    CallReturns,
}

/// The *written-when* witness for position `position` of `name`, or `None`
/// when the catalog states none (ADR-0077 §3.2). `None` means "no seed" for
/// every position but the two below: a row is added only once the callee's
/// contract is read *and* measured — a wrong witness would manufacture a fact
/// on a path the callee never wrote.
///
/// `preg_match_all` position 2 (issue #168) — measured (PHP 8.5.9): `int >= 1`
/// on the truthy branch, `0` still writes empty columns, `false` writes
/// nothing; the zero-match write is indistinguishable from `false` on the
/// falsy branch, so that side stays unseeded.
///
/// `settype` position 0 (issue #595) — measured (PHP 8.5.9) across the whole
/// (input value × type string) grid: the call answers `true` for **every** pair
/// that returns at all, and there is no `false` return anywhere in the surface.
/// The two outcomes that do not write are both *non-returns*: an unrecognized
/// type string (`'real'`, `'foo'`, `' int'`, `''`) and `'resource'` raise a
/// `ValueError`, and an object input under `'string'` raises an `Error`. Neither
/// reaches the next statement, which is why the witness is
/// [`WrittenWhen::CallReturns`] rather than a truthiness test the caller would
/// have to perform.
///
/// **The sort family** position 0 (issue #635) — twelve names whose only
/// effect is the out-state. Every one of them *declares* `: true` at
/// `PINNED_PHP`, so there is no falsy return to exclude and the witness is
/// again [`WrittenWhen::CallReturns`]. Reflection, PHP 8.5.9:
///
/// ```text
/// sort        req=1 tot=2 (&$array, $flags?)   : true
/// rsort       req=1 tot=2 (&$array, $flags?)   : true
/// asort       req=1 tot=2 (&$array, $flags?)   : true
/// arsort      req=1 tot=2 (&$array, $flags?)   : true
/// ksort       req=1 tot=2 (&$array, $flags?)   : true
/// krsort      req=1 tot=2 (&$array, $flags?)   : true
/// natsort     req=1 tot=1 (&$array)            : true
/// natcasesort req=1 tot=1 (&$array)            : true
/// shuffle     req=1 tot=1 (&$array)            : true
/// usort       req=2 tot=2 (&$array, $callback) : true
/// uasort      req=2 tot=2 (&$array, $callback) : true
/// uksort      req=2 tot=2 (&$array, $callback) : true
/// ```
///
/// The outcomes that do **not** return, probed one call at a time (PHP 8.5.9):
///
/// ```text
/// sort($string)      THROWS TypeError: Argument #1 ($array) must be of type array
/// rsort($int)        THROWS TypeError                 (likewise for every name)
/// asort($null)       THROWS TypeError
/// ksort($object)     THROWS TypeError
/// usort($a, 'no_such_function_zzz')
///                    THROWS TypeError: Argument #2 ($callback) must be a valid callback
/// usort([2,1], fn () => throw new RuntimeException)
///                    THROWS RuntimeException          (the comparator propagates)
/// ```
///
/// Two probes that a reading of the stub would have got wrong, and that the
/// *fact* side therefore relies on:
///
/// ```text
/// sort([2,1], 999)   RETURNS true      an unrecognized $flags is NOT a ValueError
/// sort([2,1], -1)    RETURNS true
/// usort([2,1], fn ($p, $q) => 'x')     RETURNS true   a non-int comparator result
/// usort([2,1], fn ($p, $q) => 0.5)     RETURNS true   is coerced, not refused
/// $a = [3,1,2]; usort($a, function ($p, $q) use (&$a) { $a[] = 99; return $p <=> $q; });
///                    $a === [1,2,3]    a comparator's own writes are DISCARDED,
///                                      so the result rests on the input alone
/// ```
///
/// **The pointer moves** `reset` / `end` position 0 (issue #635) — declared
/// `: mixed`, and `false` on an empty array is a *value*, not a refusal: the
/// array is unchanged either way (`$a = []; reset($a);` leaves `[]`), which is
/// the whole fact. A non-array argument is the same `TypeError` non-return
/// (`reset($string)`, `end($int)` both probed). `next` / `prev` share the
/// contract exactly and stay unrowed: they have no observation in the corpus,
/// so a row for them would be unattributable movement (issue #635's
/// "what NOT to chase").
///
/// **The queue ends** `array_pop` / `array_shift` position 0 (issue #635) —
/// declared `: mixed` at `PINNED_PHP`, `(&$array)`, one parameter required and
/// one total. `mixed` excludes nothing, so the witness rests entirely on the
/// probe that the empty case still *writes*:
///
/// ```text
/// $a = [1, 2];  array_pop($a)    ret=2     $a === [0 => 1]
/// $a = [];      array_pop($a)    ret=NULL  $a === []
/// $a = [1, 2];  array_shift($a)  ret=1     $a === [0 => 2]
/// $a = [];      array_shift($a)  ret=NULL  $a === []
/// array_pop($string)             THROWS TypeError
/// array_shift($null)             THROWS TypeError
/// ```
///
/// The `NULL` is a *value*, not a refusal: an empty array stays empty, which is
/// a fact about the argument exactly as `[0 => 1]` is. The only outcome that
/// writes nothing is the `TypeError`, and it does not return.
///
/// **The appends** `array_push` / `array_unshift` position 0 (issue #635) —
/// declared `: int` at `PINNED_PHP`, `(&$array, mixed ...$values)`, two
/// parameters total and one required. The `int` is the new entry count, which
/// is never a refusal value: `array_push($a)` with no values at all answers the
/// unchanged count and leaves the array alone, and there is no return that
/// means "I did not write".
///
/// ```text
/// $a = [1];      array_push($a, 2, 3)     ret=3  $a === [1, 2, 3]
/// $a = [1];      array_push($a)           ret=1  $a === [1]
/// $a = [];       array_push($a, 2)        ret=1  $a === [0 => 2]
/// $a = [1];      array_unshift($a, 0)     ret=2  $a === [0 => 0, 1 => 1]
/// $a = [1];      array_unshift($a)        ret=1  $a === [1]
/// array_push($string, 1)   THROWS TypeError: Argument #1 ($array) must be of type array
/// array_unshift($int, 1)   THROWS TypeError
/// ```
///
/// The only outcome that writes nothing is the `TypeError`, and it does not
/// return — so `CallReturns` again.
///
/// **`proc_open`** position 2 (ADR-0098 §2.2) — the one row here whose witness
/// is a *return value* because a probe said so rather than because the stub
/// left room for it. `proc_open` declares no return type at `PINNED_PHP`; it
/// answers a `resource (process)` or `false`, and on `false` it leaves `$pipes`
/// **exactly as it found it**. Probed at 8.5.10, a sentinel in `$pipes` before
/// each call:
///
/// ```text
/// proc_open(['/no/such/binary/zzz'], [0=>['pipe','r'],1=>['pipe','w']], $p)
///                                   ret=false   $p === 'SENTINEL'  (untouched)
/// proc_open(['/bin/echo','x'], [1=>['bogus']], $p)
///                                   ret=false   $p === 'SENTINEL'  (untouched)
/// proc_open(['/bin/echo','x'], [0=>['pipe','r'],2=>['pipe','w']], $p)
///                                   ret=resource  array_keys($p) === [0, 2]
/// ```
///
/// So there IS a return that means "I did not write", and it is the falsy one:
/// [`WrittenWhen::ReturnTruthy`], never `CallReturns`. The outcomes that do not
/// return are `ValueError`s raised out of the spec — a string key (`proc_open():
/// Argument #2 ($descriptor_spec) must be an integer indexed array`) and a
/// `['pipe']` with no mode (`Missing mode parameter for 'pipe'`) — and neither
/// reaches the next statement.
///
/// Every other [`out_params`] row's contract deserves the same treatment but
/// stays a decline until measured (ADR-0077 §4). A witness is not by itself a
/// fact: it says *where* a seed would be sound.
#[must_use]
pub fn out_param_written_when(name: &str, position: usize) -> Option<WrittenWhen> {
    match (name.to_ascii_lowercase().as_str(), position) {
        ("proc_open", 2) => Some(WrittenWhen::ReturnTruthy),
        ("preg_match", 2) => Some(WrittenWhen::ReturnTruthy),
        ("preg_match_all", 2) => Some(WrittenWhen::ReturnTruthy),
        ("settype", 0) => Some(WrittenWhen::CallReturns),
        (n, 0) if SORT_FAMILY.contains(&n) => Some(WrittenWhen::CallReturns),
        ("reset" | "end", 0) => Some(WrittenWhen::CallReturns),
        ("array_pop" | "array_shift", 0) => Some(WrittenWhen::CallReturns),
        ("array_push" | "array_unshift", 0) => Some(WrittenWhen::CallReturns),
        _ => None,
    }
}

/// The twelve sort names whose argument 0 carries a [`WrittenWhen::CallReturns`]
/// witness, lowercased — the probe table on [`out_param_written_when`] is this
/// list, name for name.
const SORT_FAMILY: &[&str] = &[
    "sort",
    "rsort",
    "asort",
    "arsort",
    "ksort",
    "krsort",
    "natsort",
    "natcasesort",
    "shuffle",
    "usort",
    "uasort",
    "uksort",
];

/// Whether argument `position` of the builtin `name` is passed **by value**
/// (ADR-0070), three-valued: `Some(true)` certified by value (PHP copies into
/// the parameter), `Some(false)` certified **by-reference** (aliases the
/// caller's lvalue), `None` unknown (consumer assumes the worst).
///
/// An [`out_params`] row lists every fixed positional reference parameter for
/// a name, so every other position is by value — one table answers both
/// `true` for `preg_match`'s `$s` and `false` for its `$m`.
///
/// Absence of a row is **not** a by-value statement, so a rowless name must be
/// *positively certified* below — every parameter declared by value in the
/// `PINNED_PHP` stub (everything else answers `None`). The set covers:
///
/// * the folding allowlist ([`foldable`]), pure by construction;
/// * the ADR-0062/0064 array read-position/shape-projection family lacking an
///   out-param row (`array_first`, `array_values`, …; `current`/`key` are
///   by-value, their pointer-moving siblings `reset`/`end`/`next`/`prev` are
///   rowed);
/// * alias spellings of foldable names (`chop`, `join`, `sizeof`);
/// * the **string-producer family's non-foldable members** (issue #41):
///   `addcslashes`, `escapeshellarg`, `escapeshellcmd`, `htmlspecialchars`,
///   `htmlentities`, `vsprintf` — leaving these uncertified was measured as
///   the wave's dominant precision loss (an uncertified name also drops the
///   declared-arm lane, silencing ~70 later assertions in one phpstan-src
///   fixture);
/// * the **`mb_*` string family** (issue #41): excluded from [`foldable`] for
///   its encoding-dependent *result*, but all-by-value in its *arguments* —
///   independent questions that cost the same ~70 assertions when conflated.
/// * the **array presence/list predicates** (issue #536): `array_key_exists`,
///   its `key_exists` alias, and `array_is_list`. Not [`foldable`] — the
///   allowlist refuses them for their *result* — but every parameter is by
///   value, so an uncertified name was costing the KEY its declared arms at
///   every `array_key_exists($key, $a);` site. `array_all`/`array_any` are
///   deliberately absent: their second parameter is a callback, and what a
///   callback does to the caller's variables is not a by-value question.
/// * the **type predicates** (issue #559): `is_string`, `is_int`, `is_array`,
///   … with their aliases — the very family the DR2 exemption doc names as
///   all-by-value and exempts in guard position, so leaving them uncertified
///   made an unconsumed `is_string($key);` STATEMENT cost `$key` what the
///   same call in an `if` never did. `is_callable` is the family's rowed
///   member: `&$callable_name` puts it in [`out_params`] instead.
/// * the **pure-question families** (issues #569 and #575): class reflection
///   (`get_class`, `is_a`, `is_subclass_of`, …), the `ctype_*` predicates, the
///   `*_exists` / `defined` existence questions, and `array_search`. Each asks
///   a question ABOUT its arguments and writes none of them — the option flags
///   included, since `bool $allow_string` and `bool $autoload` change what a
///   call ANSWERS and never whether it writes. None is [`foldable`]: a locale,
///   an autoloader or the runtime's loaded set decides the RESULT, which says
///   nothing about ARGUMENT reachability. The string questions of the same
///   measurement (`str_contains`, `strlen`, …) were already certified through
///   the folding allowlist and needed no row here.
/// * the **arithmetic scalar-union family** (issue #40): `min`, `max`, `pow`,
///   `array_sum`, `array_product`. Each computes a number FROM its arguments
///   and writes none of them — `mixed $value, mixed ...$values` for the
///   comparators, `mixed $num, mixed $exponent` for `pow`, `array $array` for
///   the two folds, every parameter by value at `PINNED_PHP`. None is
///   [`foldable`]: the machine word decides the RESULT of each of them
///   (`array_sum([PHP_INT_MAX, PHP_INT_MAX])` is a float), which says nothing
///   about ARGUMENT reachability. Leaving them uncertified is what the issue-40
///   differ ranking was actually measuring: the SECOND `min($ints)` in a scope
///   answered nothing, because the first had already forgotten `$ints`.
/// * **`filter_var`** (issue #597): `mixed $value, int $filter, array|int
///   $options`, all three by value at `PINNED_PHP` (`isPassedByReference()` is
///   `false` for each). Not [`foldable`]: what a filter ACCEPTS depends on the
///   engine's own parsers, which says nothing about argument reachability. The
///   `FILTER_CALLBACK` filter hands the value to a userland callback — also by
///   value, so the callback's own frame is where any write lands, never the
///   caller's variable. Uncertified, this cost exactly what issue #40 measured:
///   the second `filter_var($s, …)` in a scope answered nothing, because the
///   first had already forgotten `$s`. `filter_var_array` and `filter_input*`
///   are deliberately absent — `filter_input_array`'s own `&$result` argument
///   is a different question, and neither name has a rule here to serve.
///
/// Widening this set is a separate, measured act: every added name is a new
/// premise for every kept fact downstream. Issue #637 is one such act, and the
/// last one the hand list has to make name by name: past the lists above, a
/// rowless name is certified by the **mined arginfo table** ([`param_facts`] —
/// see this module's `mined_all_by_value` for the membership rule) rather than
/// by transcription. The hand entries stay where they are — each records WHY a
/// name matters, which the table cannot — and the table now answers for the
/// ~2,000 internal names nobody had reached.
///
/// [`param_facts`]: crate::param_facts
#[must_use]
pub fn by_value_arg(name: &str, position: usize) -> Option<bool> {
    by_value_arg_frame(name, position, true)
}

/// [`by_value_arg`] with the **mined** arm switchable (issue #637's adversarial
/// review). The arginfo table certifies a builtin's parameters as by value, which
/// answers ADR-0070 condition 2 — but a builtin that hands an argument to userland
/// through a non-`callable` type (`iterator_to_array(Traversable)` running a
/// generator body, `json_encode(JsonSerializable)`, `serialize`, `var_export`)
/// reopens §2.3's `global` route into the ONE frame whose locals are globals: the
/// top-level scope. There the walk passes `mined = false` and only the folding
/// allowlist and `CERTIFIED_EXTRA` — hand-checked never to invoke userland —
/// certify. Inside a function a callback's `global $g` reaches a different `$g`.
pub fn by_value_arg_frame(name: &str, position: usize, mined: bool) -> Option<bool> {
    /// Certified all-by-value names outside the folding allowlist, each
    /// transcribed from the `PINNED_PHP` stub. See the membership rules above.
    const CERTIFIED_EXTRA: &[&str] = &[
        "chop",     // = rtrim
        "join",     // = implode
        "sizeof",   // = count
        "array_first",
        "array_last",
        "array_key_first",
        "array_key_last",
        // By value since PHP 8.0; `&$array` siblings are rowed in `out_params`.
        "current",
        "key",
        // Shape-projection family (ADR-0062): array by value, returns new array.
        "array_values",
        "array_keys",
        "array_flip",
        "array_reverse",
        // Sibling `array_splice` takes `&$array` and has an `out_params` row.
        "array_slice",
        // Array presence/list predicates (issue #536): both parameters by value.
        "array_key_exists",
        "key_exists",
        "array_is_list",
        // Type predicates (issue #559): the DR2 family asserts.rs already
        // exempts in guard position, certified for the statement position too.
        // `is_callable` is deliberately ABSENT — `&$callable_name` is by
        // reference at position 2, so it is rowed in `out_params` instead.
        "is_string",
        "is_int",
        "is_integer", // = is_int
        "is_long",    // = is_int
        "is_float",
        "is_double",  // = is_float
        "is_bool",
        "is_array",
        "is_null",
        "is_object",
        "is_scalar",
        "is_numeric",
        "is_iterable",
        "is_countable",
        // String-producer family's non-foldable members (issue #41).
        // `escapeshellcmd` is here despite the transfer table refusing its
        // RESULT — that says nothing about ARGUMENT reachability.
        "addcslashes",
        "escapeshellarg",
        "escapeshellcmd",
        "htmlspecialchars",
        "htmlentities",
        "vsprintf",
        // `mb_*` family (issue #41): encoding-dependent RESULT excludes it from
        // `foldable`, but every ARGUMENT is by value. `mb_internal_encoding` is
        // deliberately ABSENT — it writes process-global state.
        "mb_strtolower",
        "mb_strtoupper",
        "mb_substr",
        "mb_strlen",
        "mb_strwidth",
        "mb_convert_case",
        "mb_convert_kana",
        "mb_str_split",
        "mb_str_pad",
        "mb_strpos",
        "mb_substr_count",
        "mb_convert_encoding",
        "mb_check_encoding",
        "mb_detect_encoding",
        "mb_ucfirst",
        "mb_lcfirst",
        "mb_trim",
        "mb_ltrim",
        "mb_rtrim",
        // Class-reflection family (issue #569): every parameter by value,
        // options included (`is_a`'s `bool $allow_string`, `is_subclass_of`'s
        // the same). Each asks a question ABOUT a value and writes nothing.
        "get_class",
        "get_parent_class",
        "get_debug_type",
        "gettype",
        "is_a",
        "is_subclass_of",
        "spl_object_id",
        "spl_object_hash",
        // The `ctype_*` family (issue #575): one `mixed $text` parameter, by
        // value. Not foldable — the runtime's locale decides the result.
        "ctype_alnum",
        "ctype_alpha",
        "ctype_cntrl",
        "ctype_digit",
        "ctype_graph",
        "ctype_lower",
        "ctype_print",
        "ctype_punct",
        "ctype_space",
        "ctype_upper",
        "ctype_xdigit",
        // Existence questions (issue #575): a name and an option flag, both by
        // value. `class_exists` autoloads, which is an EFFECT and not an
        // argument write — the effect lane owns that and keeps it.
        "class_exists",
        "interface_exists",
        "enum_exists",
        "trait_exists",
        "function_exists",
        "method_exists",
        "property_exists",
        "defined",
        // `array_search` (issue #575): needle, haystack and the strict flag,
        // all by value. Its sibling `in_array` is certified through the
        // folding allowlist already.
        "array_search",
        // The arithmetic scalar-union family (issue #40): the comparators are
        // variadic and by value at every position, `pow` reads two operands,
        // and the two array folds read one array. `abs`, `intdiv`, `round`,
        // `floor` and `ceil` are the family's members already certified
        // through the folding allowlist.
        "min",
        "max",
        "pow",
        "array_sum",
        "array_product",
        // `filter_var` (issue #597): value, filter and options, all by value.
        // The family's array-answering names are NOT here — see the doc above.
        "filter_var",
    ];
    match out_params(name) {
        Some(positions) => Some(!positions.contains(&position)),
        None => {
            let certified = foldable(name)
                || CERTIFIED_EXTRA.iter().any(|&f| name.eq_ignore_ascii_case(f))
                || (mined && mined_all_by_value(name));
            certified.then_some(true)
        }
    }
}

/// Whether the **mined arginfo table** ([`param_facts`], `cargo xtask
/// mine-param-facts` + `gen-catalog`) certifies every position of `name` as by
/// value (issue #637, ADR-0070 §2.1's widening discipline applied in bulk).
///
/// # Why this table and not a new one
///
/// The generated, committed, `PINNED_PHP`-pinned table php-src's parameter
/// modes belong in already exists: `param_facts_generated.rs` carries one row
/// per internal function of the mining build, `by_ref` read off
/// `ReflectionFunction::getParameters()`'s `isPassedByReference()` — the
/// engine's own arginfo, which is what PHP dispatches on. Mining a second table
/// from the same source would be the failure its own doc names: a second
/// transcription agrees with the first wherever the first is wrong. So this arm
/// READS that table; it adds no data, and a `PINNED_PHP` bump regenerates one
/// file rather than two.
///
/// The reading is analysis-time-free in ADR-0094's sense: the row is a static
/// `&'static [usize]`, so a replay and a `--no-php` run answer identically to a
/// run with a live sidecar (ADR-0070 §4 stays true by construction).
///
/// # The membership rule, and why each exclusion is not conservatism theatre
///
/// * **`by_ref` must be empty.** A name with any reference parameter keeps
///   answering from its [`out_params`] row, or keeps answering `None` when it
///   has none — this arm never invents a row (issue #637's "what NOT to
///   chase"). That is what leaves `sscanf`, `fscanf`, `array_multisort`,
///   `extract`, `exec` and `parse_str` exactly where they were: their by-ref
///   tails are open-ended or unrowed, and a positional answer over them would
///   certify the very position the engine writes through.
/// * **No [`callback_carriers`] row of any shape.** A builtin that invokes a
///   userland callback re-opens the sideways route ADR-0070 §2.3 closes for a
///   project callee with the poison flag: the callback's own body may reach a
///   caller local through `global`, and this table says nothing about it. The
///   callback-taking names Steins actually reasons about are certified by the
///   hand lists above, where the argument was made.
///
///   That predicate is the fold seam's own, and shared with it since issue
///   #382 rather than restated here. Restating it is how this arm came to
///   certify `ob_start` and `pcntl_signal` while refusing
///   `register_shutdown_function` — the same Deferred family, caught only
///   because the effects pass happened to row one of the three (issue #705).
///
/// A name the mining build did not have answers `false` here and `None` there:
/// the forgetting floor, unchanged, for every userland, vendor and unloaded
/// extension name (ADR-0094's extension set is the function catalog's).
///
/// [`param_facts`]: crate::param_facts
/// [`invocation_shape`]: crate::invocation_shape
fn mined_all_by_value(name: &str) -> bool {
    let Some(facts) = crate::param_facts(name) else { return false };
    facts.by_ref.is_empty() && callback_carriers(name).is_empty()
}

#[cfg(test)]
mod tests {
    use crate::fold::{PORTABLE, REFUSED, UNVERIFIED};
    use crate::{
        FailureArms, FailureCause, engine_method_by_value, failure_arms, foldable,
        invocation_shape, iterates_its_argument, param_facts, param_facts_generated,
        param_facts_mined, retains_reference,
    };
    use super::{
        WrittenWhen, by_value_arg, callables_in_array_param, effect_labels,
        engine_constructor_by_value, out_param_written_when, out_params, variadic_tail_is_data,
    };

    /// `printf` and `vprintf`: the output label beside the two setting reads of the family.
    const PRINTF_OUTPUT: [&str; 3] =
        ["io.output.buffer", "reads-global.locale", "reads-global.precision"];

    #[test]
    fn an_engine_method_takes_references_only_where_reflection_says_so() {
        for (class, method) in
            [("PharData", "buildFromIterator"), ("\\DateTimeInterface", "format"), ("PDO", "exec")]
        {
            assert!(engine_method_by_value(class, method), "{class}::{method}");
        }
        for (class, method) in [
            ("PDOStatement", "bindParam"),
            ("mysqli_stmt", "bind_result"),
            ("NumberFormatter", "parse"),
            // Not a method of the class: a subclass may add it.
            ("PDO", "hold"),
            ("NoSuchClass", "m"),
        ] {
            assert!(!engine_method_by_value(class, method), "{class}::{method}");
        }
        // The functions whose callback or bind keeps the reference (ADR-0110).
        assert!(retains_reference("\\array_walk") && !retains_reference("sort"));
        assert!(iterates_its_argument("iterator_count") && !iterates_its_argument("count"));
    }

    #[test]
    fn colored_builtins_carry_their_label() {
        assert_eq!(effect_labels("rand"), Some(&["nondeterministic.random"][..]));
        assert_eq!(effect_labels("time"), Some(&["nondeterministic.time"][..]));
        assert_eq!(effect_labels("file_get_contents"), Some(&["io"][..]));
        assert_eq!(effect_labels("file_put_contents"), Some(&["io"][..]));
        assert_eq!(effect_labels("fopen"), Some(&["io"][..]));
        assert_eq!(effect_labels("scandir"), Some(&["io"][..]));
        assert_eq!(effect_labels("unlink"), Some(&["io"][..]));
        assert_eq!(effect_labels("file_exists"), Some(&["io"][..]));
        assert_eq!(effect_labels("mkdir"), Some(&["io"][..]));
        assert_eq!(
            super::narrowed_stream_labels("unlink", Some(Literal("/tmp/x")), None),
            Some(vec!["io.files.write"])
        );
        assert_eq!(
            super::narrowed_stream_labels("file_exists", Some(Literal("/tmp/x")), None),
            Some(vec!["io.files.read"])
        );
        assert_eq!(effect_labels("printf"), Some(&PRINTF_OUTPUT[..]));
        assert_eq!(effect_labels("error_log"), Some(&["io"][..]));
        assert_eq!(
            effect_labels("setlocale"),
            Some(&["writes-global.locale", "reads-global.env"][..])
        );
        assert_eq!(effect_labels("getenv"), Some(&["reads-global.env"][..]));
        assert_eq!(effect_labels("srand"), Some(&["writes-global"][..]));
        assert_eq!(effect_labels("mt_srand"), Some(&["writes-global"][..]));
        assert_eq!(effect_labels("clearstatcache"), Some(&["writes-global"][..]));
    }

    /// ADR-0101 §2.4: the locale cell's rows. The printf family reads it (and, with
    /// D4, the `precision` cell a `%s` of a float renders through), the `v`
    /// spellings follow their siblings, `printf` keeps its output label beside the
    /// reads, `setlocale` writes the locale (and reads the environment for `''` and
    /// `null`), and the three readers report it.
    #[test]
    fn the_locale_cell_rows() {
        const READ: Option<&[&str]> = Some(&["reads-global.locale"]);
        const PRINTF: Option<&[&str]> =
            Some(&["reads-global.locale", "reads-global.precision"]);
        let output = Some(&PRINTF_OUTPUT[..]);
        for name in ["localeconv", "nl_langinfo", "strcoll"] {
            assert_eq!(effect_labels(name), READ, "{name}");
        }
        for name in ["sprintf", "vsprintf", "SPRINTF"] {
            assert_eq!(effect_labels(name), PRINTF, "{name}");
        }
        for name in ["printf", "vprintf"] {
            assert_eq!(effect_labels(name), output, "{name} keeps its output label");
        }
        assert_eq!(effect_labels("vsprintf"), effect_labels("sprintf"));
        assert_eq!(effect_labels("vprintf"), effect_labels("printf"));
        assert_eq!(
            effect_labels("setlocale"),
            Some(&["writes-global.locale", "reads-global.env"][..]),
            "the write, and the environment read of `''` and `null`"
        );
        // Every label the rows use is a registry entry.
        for name in ["sprintf", "printf", "setlocale", "strcoll"] {
            for label in effect_labels(name).expect(name) {
                assert!(crate::is_known_label(label), "{label} is not registered");
            }
        }
        // The stream writers of the same family have no row (issue #989).
        for name in ["fprintf", "vfprintf"] {
            assert_eq!(effect_labels(name), None, "{name}");
        }
    }

    /// ADR-0101 §3.9, S4: the locale readers beyond printf. Each name php-src shows consulting
    /// the locale on every call carries the read, the mode-conditional ones carry it as the upper
    /// bound their gate narrows, `strftime` carries it beside the clock, `ctype_digit` and
    /// `ctype_xdigit` carry nothing, and `number_format` is certified with no row.
    #[test]
    fn the_locale_readers_beyond_printf() {
        const READ: Option<&[&str]> = Some(&["reads-global.locale"]);
        for name in [
            "ctype_alnum", "ctype_alpha", "ctype_cntrl", "ctype_graph", "ctype_lower",
            "ctype_print", "ctype_punct", "ctype_space", "ctype_upper", "basename", "BaseName",
            "strnatcmp", "strnatcasecmp", "escapeshellarg", "strip_tags", "parse_url", "pathinfo",
            "substr_compare", "sort", "rsort", "asort", "arsort", "ksort", "krsort",
        ] {
            assert_eq!(effect_labels(name), READ, "{name}");
        }
        assert_eq!(
            effect_labels("gmstrftime"),
            Some(&["reads-global.locale", "nondeterministic.time"][..])
        );
        assert_eq!(
            effect_labels("strftime"),
            Some(&["reads-global.locale", "reads-global.timezone", "nondeterministic.time"][..])
        );
        for name in ["ctype_digit", "ctype_xdigit", "natsort", "usort", "array_multisort"] {
            assert_eq!(effect_labels(name), None, "{name} has no row");
        }
        assert_eq!(effect_labels("number_format"), None);
        assert!(super::certified_at_call_site("number_format"));
        // Names that read nothing keep the row they had.
        assert_eq!(effect_labels("strcasecmp"), None);
        assert_eq!(effect_labels("strtoupper").map(<[_]>::len), Some(0));
    }

    /// A `setlocale` call whose only locale is a written non-empty string reads
    /// no environment, so it narrows to the write; `''`, a third argument
    /// and any other name keep the row, and the exact string `'0'` is the query,
    /// which reads the cell and writes nothing.
    #[test]
    fn a_literal_locale_narrows_setlocale_to_the_write() {
        let write = Some(&["writes-global.locale"][..]);
        for locale in ["C", "de_DE.UTF-8", "LC_ALL=C", "0.", " "] {
            assert_eq!(super::narrowed_setlocale_labels("setlocale", locale, 2), write, "{locale:?}");
            assert_eq!(super::narrowed_setlocale_labels("SetLocale", locale, 2), write);
        }
        assert_eq!(super::narrowed_setlocale_labels("setlocale", "", 2), None, "the environment");
        let read = Some(&["reads-global.locale"][..]);
        assert_eq!(super::narrowed_setlocale_labels("setlocale", "0", 2), read, "the query form");
        assert_eq!(super::narrowed_setlocale_labels("SETLOCALE", "0", 2), read);
        assert_eq!(super::narrowed_setlocale_labels("setlocale", "0", 3), None, "a fallback locale");
        assert_eq!(super::narrowed_setlocale_labels("setlocale", "0", 1), None);
        assert_eq!(super::narrowed_setlocale_labels("putenv", "0", 2), None, "only setlocale");
        // php-src compares the whole string with "0": `"0\0x"` is a locale named `0`, not the query.
        for nul in ["\0", "\0C", "0\0x"] {
            assert_eq!(super::narrowed_setlocale_labels("setlocale", nul, 2), None, "{nul:?}");
        }
        assert_eq!(super::narrowed_setlocale_labels("setlocale", "C\0x", 2), write, "cut at the NUL");
        assert_eq!(super::narrowed_setlocale_labels("setlocale", "C", 3), None, "a fallback locale");
        assert_eq!(super::narrowed_setlocale_labels("setlocale", "C", 1), None);
        assert_eq!(super::narrowed_setlocale_labels("putenv", "C", 2), None, "only setlocale");
    }

    /// Sibling rows the locale slice must not move: the output flushers keep the plain output
    /// label, the dumpers carry it beside the precision read (ADR-0101 §3.15), the other global
    /// writers stay `writes-global`, and the reads of other cells stay `reads-global`.
    #[test]
    fn the_locale_cell_leaves_its_neighbours_alone() {
        for name in ["flush", "ob_flush"] {
            assert_eq!(effect_labels(name), Some(&["io.output.buffer"][..]), "{name}");
        }
        for name in ["print_r", "var_dump", "var_export", "debug_zval_dump"] {
            let both = &["io.output.buffer", "reads-global.precision"][..];
            assert_eq!(effect_labels(name), Some(both), "{name}");
        }
        for name in ["ini_set", "ini_alter", "ini_restore"] {
            assert_eq!(effect_labels(name), Some(&["writes-global"][..]), "{name}");
        }
        assert_eq!(effect_labels("ini_get"), Some(&["reads-global"][..]));
    }

    /// ADR-0101 §3.14, S6b-1: the time family. The functions that format or build a local time
    /// carry the timezone read beside the clock (the call site drops the clock where a timestamp
    /// is supplied), the `gm*` spellings carry the clock alone, the zone accessors read and write
    /// the timezone cell, `checkdate` has no row, and the constructors carry both as the upper
    /// bound their call narrows (S6b-2, §3.17).
    #[test]
    fn the_time_family_reads_the_timezone_cell_and_the_clock() {
        const ZONE: &str = "reads-global.timezone";
        for name in ["date", "DATE", "mktime", "strtotime", "idate", "getdate", "localtime"] {
            assert_eq!(effect_labels(name), Some(&[ZONE, "nondeterministic.time"][..]), "{name}");
        }
        for name in ["time", "microtime", "hrtime", "gmdate", "gmmktime"] {
            assert_eq!(effect_labels(name), Some(&["nondeterministic.time"][..]), "{name}");
        }
        assert_eq!(effect_labels("date_default_timezone_get"), Some(&[ZONE][..]));
        assert_eq!(
            effect_labels("date_default_timezone_set"),
            Some(&["writes-global.timezone"][..])
        );
        assert_eq!(effect_labels("checkdate"), None);
        for name in ["date_create", "date_create_immutable", "date_create_from_format"] {
            assert_eq!(effect_labels(name), Some(&[ZONE, "nondeterministic.time"][..]), "{name}");
        }
        let row = Some(&[ZONE, "nondeterministic.time"][..]);
        assert_eq!(method_effect_labels("DateTime", "__construct"), row);
    }

    /// ADR-0101 S6c: the environment block. `getenv` reads it at every arity and `putenv` writes
    /// it, so both carry the env cell's labels. `setlocale` also names the cell, for its
    /// environment read (`''` and `null`, #1020), beside its write. The `$_ENV` superglobal is not
    /// a function and has no row; the `apache_*` pair is SAPI-provided and has none either (see
    /// `docs/internal-spec/catalog.md`).
    #[test]
    fn the_env_cell_has_a_read_row_and_a_write_row() {
        assert_eq!(effect_labels("getenv"), Some(&["reads-global.env"][..]));
        assert_eq!(effect_labels("putenv"), Some(&["writes-global.env"][..]));
        assert_eq!(
            effect_labels("setlocale"),
            Some(&["writes-global.locale", "reads-global.env"][..])
        );
        for name in ["apache_getenv", "apache_setenv", "ini_get"] {
            let labels = effect_labels(name).unwrap_or(&[]);
            assert!(!labels.iter().any(|l| l.contains("global.env")), "{name}: {labels:?}");
        }
    }

    /// ADR-0101 S6e: the residue cell's rows. The bcmath functions carry the read as an upper
    /// bound their `$scale` narrows; `bcscale` and `error_reporting` read and write; the include
    /// path pair reads and writes; `set_time_limit` writes `max_execution_time`; `ini_get_all`
    /// reads the parent. `bcceil`, `bcfloor` and `bcround` take no scale and carry the empty row
    /// (ADR-0101 §3.20).
    #[test]
    fn the_residue_cell_has_its_rows() {
        let read = "reads-global.ini";
        let write = "writes-global.ini";
        for name in ["bcadd", "bcsub", "bcpowmod", "bcsqrt", "bcdivmod", "get_include_path"] {
            assert_eq!(effect_labels(name), Some(&[read][..]), "{name}");
        }
        for name in ["bcscale", "error_reporting", "set_include_path"] {
            assert_eq!(effect_labels(name), Some(&[read, write][..]), "{name}");
        }
        assert_eq!(effect_labels("set_time_limit"), Some(&[write][..]));
        assert_eq!(effect_labels("ini_get_all"), Some(&["reads-global"][..]));
        for name in ["bcceil", "bcfloor", "bcround"] {
            assert_eq!(effect_labels(name), Some(&[][..]), "{name} takes no scale: empty row");
        }
    }

    /// ADR-0101 §3.20 (issue #1000): the readers and setters of a built `DateTime` or
    /// `DateTimeImmutable`, `DateTimeZone`'s constructor, `getName` and `getOffset`, and
    /// `DateTime::createFromTimestamp` read neither the default zone nor the clock, so each carries
    /// the empty row. The methods are not final, so a bound receiver gets no answer from
    /// `final_method_effect_labels`, and a subclass is a different class key.
    #[test]
    fn the_built_value_and_zone_rows_are_empty() {
        use super::final_method_effect_labels;
        for class in ["DateTime", "DateTimeImmutable"] {
            for method in [
                "format",
                "getTimestamp",
                "getTimezone",
                "getOffset",
                "setTimestamp",
                "setTime",
                "setDate",
                "setISODate",
                "setTimezone",
            ] {
                assert_eq!(method_effect_labels(class, method), Some(&[][..]), "{class}::{method}");
                assert_eq!(final_method_effect_labels(class, method), None, "{class}::{method}");
            }
            // `modify` warns on PHP below 8.3 (reaches a handler): no row on any version.
            assert_eq!(method_effect_labels(class, "modify"), None, "{class}::modify");
        }
        assert_eq!(method_effect_labels("DateTime", "createFromTimestamp"), Some(&[][..]));
        for method in ["__construct", "getName", "getOffset"] {
            assert_eq!(method_effect_labels("DateTimeZone", method), Some(&[][..]), "{method}");
        }
        assert_eq!(method_effect_labels("App\\MyDate", "format"), None, "a user subclass");
    }

    /// An empty effect row says nothing about throws (ADR-0101 §3.20, issue #1000). The throw lane
    /// reads `throws_of` and `method_throws`, and the effect table feeds neither. `bcround('x')`
    /// raises `ValueError` and the catalog states no throw for it, so the empty row must not make it
    /// throw-free, and `new DateTimeZone('bad')` raises `DateInvalidTimeZoneException`, which the
    /// catalog does not state either.
    #[test]
    fn an_empty_row_states_no_throw() {
        use crate::builtins::method_throws;
        use crate::knowledge::throws_of;
        for name in ["bcceil", "bcfloor", "bcround"] {
            assert_eq!(effect_labels(name), Some(&[][..]), "{name}");
            assert_eq!(throws_of(name), None, "{name} raises ValueError on a malformed number");
        }
        for (class, method) in [("DateTimeZone", "__construct"), ("DateTime", "modify")] {
            assert_eq!(method_throws(class, method), None, "{class}::{method} can raise");
        }
    }

    #[test]
    fn foldable_builtins_are_catalogued_pure() {
        for name in ["strtolower", "strlen", "abs", "trim", "count"] {
            assert_eq!(effect_labels(name), Some(&[][..]), "{name} should be pure");
            assert!(foldable(name));
        }
    }

    /// Uncatalogued is a real answer and not a leftover.
    ///
    /// Both of this test's previous examples stopped being ones — `proc_open`
    /// when the process family was coloured, `mysqli_query` when the database
    /// families were. What is left is an unknown name and the parts of those
    /// families deliberately left alone, which
    /// `the_database_families_are_coloured_where_they_talk_to_the_server`
    /// argues for by name.
    #[test]
    fn uncatalogued_builtins_are_none() {
        for name in ["some_unknown_fn", "mysqli_error", "mysqli_real_escape_string", "pg_last_error"] {
            assert_eq!(effect_labels(name), None, "{name} must be uncatalogued");
        }
    }

    /// The procedural database families, coloured by one rule: **talks to the
    /// server**.
    ///
    /// `io.db` has existed since ADR-0018 and `PDO`'s methods return it, so
    /// `$pdo->query($sql)` in a declared-pure function was reported while
    /// `mysqli_query($c, $sql)` was silent — the audit's last seeding gap.
    ///
    /// What is deliberately NOT coloured, and why it is a separate question:
    ///
    /// * **error and metadata accessors** (`mysqli_error`, `mysqli_num_rows`,
    ///   `pg_last_error`) read state the extension already holds for a buffered
    ///   result. On an UNBUFFERED one some of them do reach the wire, and
    ///   telling those apart is a property of the call site's earlier
    ///   `MYSQLI_USE_RESULT`, which a name-keyed table cannot see — the same
    ///   shape as `fwrite`'s `STDOUT` destination, deferred for the same reason.
    /// * **`mysqli_real_escape_string`** consults the connection's charset and
    ///   sends nothing.
    /// * **the `*_fetch_*` families**, for the buffered/unbuffered reason above.
    #[test]
    fn the_database_families_are_coloured_where_they_talk_to_the_server() {
        for name in [
            "mysqli_connect", "mysqli_query", "mysqli_multi_query", "mysqli_prepare",
            "mysqli_stmt_execute", "mysqli_commit", "mysqli_rollback", "mysqli_close",
            "pg_connect", "pg_query", "pg_query_params", "pg_send_query", "pg_get_result",
            "pg_copy_from", "pg_close",
            "odbc_connect", "odbc_exec", "odbc_execute", "odbc_commit", "odbc_close",
        ] {
            assert_eq!(effect_labels(name), Some(&["io.db"][..]), "{name} reaches the server");
        }
        // Case-insensitive like every other row. The tail is upper-cased rather
        // than the head: a capitalised-word-underscore-capitalised-word shape
        // reads as a private class name to the leak tripwire, and it is right to.
        assert_eq!(effect_labels("mysqli_QUERY"), Some(&["io.db"][..]));
        // And the deliberate exclusions, so the boundary is asserted rather than
        // implied by absence.
        for name in [
            "mysqli_error",
            "mysqli_num_rows",
            "mysqli_real_escape_string",
            "mysqli_fetch_assoc",
            "pg_last_error",
            "pg_fetch_assoc",
        ] {
            assert_eq!(effect_labels(name), None, "{name} is the buffered/local half");
        }
    }

    /// The process family, whole (effects_gaps.md's seeding gap): every builtin
    /// that starts a child carries `io.process`, and the ones that RELAY the
    /// child's output to the parent's carry `io.output` beside it.
    ///
    /// The split is the whole content of the rows. `exec` captures into its
    /// by-ref array and returns the last line, `shell_exec` returns the output
    /// as a string, `popen`/`proc_open` hand back pipes — none of them writes to
    /// the parent's output, so claiming `io.output` there would convict a
    /// declared-`io.process` function of an effect it does not have.
    #[test]
    fn every_child_process_builtin_is_coloured() {
        for name in ["exec", "shell_exec", "popen", "proc_open"] {
            assert_eq!(effect_labels(name), Some(&["io.process"][..]), "{name} runs a child");
        }
        for name in ["system", "passthru"] {
            assert_eq!(
                effect_labels(name),
                Some(&["io.process", "io.output"][..]),
                "{name} runs a child AND relays its output"
            );
        }
    }

    /// Handler and wrapper registration (effects_gaps.md §5): a write to the
    /// engine's own dispatch table, which every later call in the process reads.
    ///
    /// Paired with the read side of the same table, so the test says what the
    /// colour means rather than repeating the list: registering is
    /// `writes-global`, and the eventual invocation is somebody else's effect —
    /// `invocation_shape` is what carries it (ADR-0033).
    #[test]
    fn registering_a_handler_writes_global_state() {
        for name in [
            "set_error_handler",
            "set_exception_handler",
            "spl_autoload_register",
            "spl_autoload_unregister",
            "stream_wrapper_register",
            "stream_wrapper_unregister",
            "stream_wrapper_restore",
            "register_shutdown_function",
            "register_tick_function",
            "unregister_tick_function",
        ] {
            assert_eq!(effect_labels(name), Some(&["writes-global"][..]), "{name} writes dispatch state");
        }
        // The seeding pair sits on the same colour for the same reason, and the
        // DRAW stays nondeterministic — writing the RNG state is not reading it.
        assert_eq!(effect_labels("mt_srand"), Some(&["writes-global"][..]));
        assert_eq!(effect_labels("mt_rand"), Some(&["nondeterministic.random"][..]));
    }

    #[test]
    fn effect_labels_are_case_insensitive() {
        assert_eq!(effect_labels("RAND"), Some(&["nondeterministic.random"][..]));
        assert_eq!(effect_labels("File_Put_Contents"), Some(&["io"][..]));
        assert_eq!(effect_labels("STRTOLOWER"), Some(&[][..]));
        assert_eq!(
            super::narrowed_stream_labels("UnLink", Some(Literal("/tmp/x")), None),
            Some(vec!["io.files.write"])
        );
    }

    use super::{final_method_effect_labels, method_effect_labels};

    #[test]
    fn pdo_methods_are_colored_io_db() {
        for method in ["query", "exec", "prepare", "setAttribute"] {
            assert_eq!(
                method_effect_labels("PDO", method),
                Some(&["io.db"][..]),
                "PDO::{method} is io.db"
            );
        }
        for method in ["execute", "fetch", "fetchAll"] {
            assert_eq!(
                method_effect_labels("PDOStatement", method),
                Some(&["io.db"][..]),
                "PDOStatement::{method} is io.db"
            );
        }
    }

    /// `setFetchMode` stores a mode, a class name or an object on the statement and
    /// runs nothing itself, but the next fetch observes the store: `writes-this`,
    /// with the class it registers charged by its reach row.
    #[test]
    fn registering_a_fetch_mode_writes_this_and_registering_an_attribute_is_io_db() {
        let this = Some(&["writes-this"][..]);
        assert_eq!(method_effect_labels("PDOStatement", "setFetchMode"), this);
        assert_eq!(method_effect_labels("pdostatement", "SETFETCHMODE"), this);
        assert_eq!(method_effect_labels("PDO", "setFetchMode"), None, "a PDOStatement method");
        assert_eq!(method_effect_labels("PDOStatement", "setAttribute"), None, "a PDO method");
        // A subclass can override either, so neither is final.
        assert_eq!(final_method_effect_labels("PDOStatement", "setFetchMode"), None);
        assert_eq!(final_method_effect_labels("PDO", "setAttribute"), None);
    }

    #[test]
    fn method_rows_match_both_keys_case_insensitively() {
        assert_eq!(method_effect_labels("pdo", "QUERY"), Some(&["io.db"][..]));
        assert_eq!(method_effect_labels("PdoStatement", "FetchAll"), Some(&["io.db"][..]));
    }

    #[test]
    fn constructor_rows_cover_the_connection_the_clock_and_the_stores() {
        assert_eq!(method_effect_labels("PDO", "__construct"), Some(&["io.db"][..]));
        let time = Some(&["reads-global.timezone", "nondeterministic.time"][..]);
        assert_eq!(method_effect_labels("DateTimeImmutable", "__CONSTRUCT"), time);
        assert_eq!(method_effect_labels("datetime", "__construct"), time);
        assert_eq!(method_effect_labels("ArrayObject", "__construct"), Some(&[][..]));
        assert_eq!(method_effect_labels("stdClass", "__construct"), Some(&[][..]));
    }

    /// Every spelling of "build a date from a string" reads the zone and the clock
    /// the way `new DateTime(...)` does (issue #848, ADR-0101 §3.17), and the
    /// copying factories read nothing.
    #[test]
    fn the_date_factories_share_the_constructors_clock_row() {
        let time = Some(&["reads-global.timezone", "nondeterministic.time"][..]);
        for name in [
            "date_create",
            "date_create_immutable",
            "date_create_from_format",
            "date_create_immutable_from_format",
            "DATE_CREATE",
        ] {
            assert_eq!(super::effect_labels(name), time, "{name}");
        }
        assert_eq!(method_effect_labels("DateTime", "createFromFormat"), time);
        assert_eq!(method_effect_labels("datetimeimmutable", "CREATEFROMFORMAT"), time);
        assert_eq!(method_effect_labels("DateTime", "createFromImmutable"), Some(&[][..]));
        assert_eq!(method_effect_labels("DateTimeImmutable", "createFromMutable"), Some(&[][..]));
        for class in ["DateTime", "DateTimeImmutable"] {
            assert_eq!(method_effect_labels(class, "createFromInterface"), Some(&[][..]));
            // A subclass may override a static factory, so none binds one.
            assert_eq!(final_method_effect_labels(class, "createFromFormat"), None);
        }
        // Each copy goes one way only, and the other factories stay uncatalogued.
        assert_eq!(method_effect_labels("DateTime", "createFromMutable"), None);
        assert_eq!(method_effect_labels("DateTimeImmutable", "createFromImmutable"), None);
        assert_eq!(method_effect_labels("DateTime", "__set_state"), None);
    }

    #[test]
    fn every_engine_throwable_constructs_purely_and_nothing_else_is_assumed() {
        let engine = ["Exception", "InvalidArgumentException", "TypeError", "ErrorException"];
        for class in engine {
            assert_eq!(method_effect_labels(class, "__construct"), Some(&[][..]), "{class}");
        }
        // A user class, and an engine class with no row, stay uncatalogued.
        assert_eq!(method_effect_labels("App\\Exception", "__construct"), None);
        assert_eq!(method_effect_labels("SplFileObject", "__construct"), None);
        // A constructor row says nothing about the class's other methods.
        assert_eq!(method_effect_labels("ArrayObject", "getIterator"), None);
    }

    #[test]
    fn the_throwable_accessors_are_pure_on_every_engine_throwable() {
        let accessors = [
            "getMessage",
            "getCode",
            "getFile",
            "getLine",
            "getPrevious",
            "getTrace",
            "getTraceAsString",
        ];
        let engine = ["Exception", "Error", "RuntimeException", "TypeError", "Throwable"];
        for class in engine {
            for method in accessors {
                let row = Some(&[][..]);
                assert_eq!(method_effect_labels(class, method), row, "{class}::{method}");
                assert_eq!(final_method_effect_labels(class, method), row, "{class}::{method}");
            }
        }
        assert_eq!(method_effect_labels("exception", "GETMESSAGE"), Some(&[][..]));
        // `__toString` is not final, and a subclass may override it.
        assert_eq!(method_effect_labels("Exception", "__toString"), None);
        // A user class, and an engine class outside `Throwable`, stay uncatalogued.
        assert_eq!(method_effect_labels("App\\Oops", "getMessage"), None);
        assert_eq!(method_effect_labels("ArrayObject", "getMessage"), None);
    }

    #[test]
    fn only_a_throwable_or_a_reach_rowed_constructor_is_stated_by_value() {
        for class in [
            "Exception", "RuntimeException", "ErrorException", "TypeError", "DateTime", "PDO",
            "ArrayObject",
        ] {
            assert!(engine_constructor_by_value(class), "{class}");
        }
        // No claim for a class the catalog does not row, or one it does not know.
        for class in ["SplFileObject", "App\\Exception"] {
            assert!(!engine_constructor_by_value(class), "{class}");
        }
    }

    #[test]
    fn only_a_final_engine_method_answers_for_a_subclass() {
        // Rows a subclass can override answer only for the exact class.
        assert_eq!(final_method_effect_labels("PDO", "query"), None);
        assert_eq!(final_method_effect_labels("DateTime", "__construct"), None);
        assert_eq!(final_method_effect_labels("Exception", "__construct"), None);
        assert_eq!(final_method_effect_labels("Exception", "__toString"), None);
        assert_eq!(final_method_effect_labels("Foo", "getMessage"), None);
    }

    #[test]
    fn uncatalogued_methods_stay_none() {
        assert_eq!(method_effect_labels("PDO", "getAttribute"), None);
        assert_eq!(method_effect_labels("PDO", "beginTransaction"), None);
        assert_eq!(method_effect_labels("mysqli", "query"), None);
        assert_eq!(method_effect_labels("Foo", "query"), None);
    }

    #[test]
    fn out_param_rows_carry_the_stub_positions() {
        assert_eq!(out_params("preg_match"), Some(&[2][..]));
        assert_eq!(out_params("preg_match_all"), Some(&[2][..]));
        assert_eq!(out_params("similar_text"), Some(&[2][..]));
        assert_eq!(out_params("str_replace"), Some(&[3][..]));
        assert_eq!(out_params("str_ireplace"), Some(&[3][..]));
        // `preg_replace(..., $subject, $limit, &$count)` — count is 4, not 3.
        assert_eq!(out_params("preg_replace"), Some(&[4][..]));
        assert_eq!(out_params("preg_replace_callback"), Some(&[4][..]));
        assert_eq!(out_params("preg_replace_callback_array"), Some(&[3][..]));
        for f in ["sort", "usort", "shuffle", "array_push", "array_pop", "reset", "settype"] {
            assert_eq!(out_params(f), Some(&[0][..]), "{f} writes argument 0");
        }
        assert_eq!(out_params("PREG_MATCH"), Some(&[2][..]));
    }

    #[test]
    fn the_written_when_witness_is_stated_for_the_measured_rows_only() {
        assert_eq!(out_param_written_when("preg_match", 2), Some(WrittenWhen::ReturnTruthy));
        assert_eq!(out_param_written_when("PREG_MATCH", 2), Some(WrittenWhen::ReturnTruthy));
        assert_eq!(out_param_written_when("preg_match_all", 2), Some(WrittenWhen::ReturnTruthy));
        // The statement-position witness (issue #595): `settype` has no falsy
        // return to exclude, so the write rides on the call returning at all.
        assert_eq!(out_param_written_when("settype", 0), Some(WrittenWhen::CallReturns));
        assert_eq!(out_param_written_when("SETTYPE", 0), Some(WrittenWhen::CallReturns));
        assert_eq!(out_param_written_when("settype", 1), None, "the type string is by value");
        for p in [0, 1, 3, 4] {
            assert_eq!(out_param_written_when("preg_match", p), None, "position {p} is by value");
            assert_eq!(out_param_written_when("preg_match_all", p), None, "position {p} is by value");
        }
        for f in ["similar_text", "str_replace", "array_walk"] {
            for p in 0..5 {
                assert_eq!(out_param_written_when(f, p), None, "{f} states no witness yet");
            }
        }
    }

    #[test]
    fn the_queue_ends_write_even_when_the_array_was_empty() {
        // `array_pop([])` answers `NULL` and leaves `[]` — a value, not a
        // refusal, so the witness is the same as for a non-empty pop.
        for f in ["array_pop", "array_shift", "ARRAY_SHIFT"] {
            assert_eq!(out_param_written_when(f, 0), Some(WrittenWhen::CallReturns), "{f}");
        }
        for f in ["array_pop", "array_shift"] {
            for p in 1..5 {
                assert_eq!(out_param_written_when(f, p), None, "{f} argument {p} is by value");
            }
        }
    }

    #[test]
    fn an_append_writes_even_when_it_was_given_no_values() {
        // `array_push($a)` answers the unchanged count and leaves the array
        // alone — the `int` return is never a refusal.
        for f in ["array_push", "array_unshift", "ARRAY_PUSH"] {
            assert_eq!(out_param_written_when(f, 0), Some(WrittenWhen::CallReturns), "{f}");
        }
        // The variadic tail is data, not a reference — only position 0 is rowed.
        for f in ["array_push", "array_unshift"] {
            for p in 1..5 {
                assert_eq!(out_param_written_when(f, p), None, "{f} argument {p} is by value");
            }
        }
    }

    #[test]
    fn the_sort_family_and_the_pointer_moves_write_on_every_returning_path() {
        for f in [
            "sort", "rsort", "asort", "arsort", "ksort", "krsort", "natsort", "natcasesort",
            "shuffle", "usort", "uasort", "uksort", "reset", "end",
        ] {
            assert_eq!(
                out_param_written_when(f, 0),
                Some(WrittenWhen::CallReturns),
                "{f} declares no falsy return, so returning at all is the witness"
            );
            assert_eq!(out_params(f), Some(&[0][..]), "{f} writes argument 0");
            for p in 1..5 {
                assert_eq!(out_param_written_when(f, p), None, "{f} argument {p} is by value");
            }
        }
        assert_eq!(out_param_written_when("SHUFFLE", 0), Some(WrittenWhen::CallReturns));
        // `next`/`prev` share `reset`/`end`'s contract and stay unmeasured on
        // purpose: no corpus observation would attribute their movement.
        for f in ["next", "prev"] {
            assert_eq!(out_param_written_when(f, 0), None, "{f} states no witness yet");
        }
    }

    #[test]
    fn a_witness_never_appears_at_a_by_value_position() {
        for f in ["preg_match", "preg_match_all", "sort", "str_replace", "similar_text", "settype"] {
            for p in 0..6 {
                if out_param_written_when(f, p).is_some() {
                    assert_eq!(by_value_arg(f, p), Some(false), "{f} argument {p}");
                }
            }
        }
    }

    // ---- The engine countersigns the two hand-transcribed parameter tables ----
    //
    // `param_facts` is `ReflectionFunction` over the resident engine, mined by
    // `cargo xtask mine-param-facts`. Everything below is a claim these tables
    // make that the engine can contradict — which is the property the previous
    // by-ref check did not have: `by_value_arg` falls back to `out_params`, so a
    // name with no row answered "by value" at every position and the loop
    // skipped exactly the omission it was hunting (issue #382).

    /// The anti-vacuity guard, and the reason every test below can be trusted:
    /// a name nobody mined has no facts to disagree with, so an unmined
    /// foldable name is a FAILURE rather than a quiet pass.
    #[test]
    fn every_foldable_name_was_mined() {
        for name in PORTABLE.iter().chain(REFUSED).chain(UNVERIFIED) {
            assert!(
                param_facts_mined(name),
                "{name} is foldable but absent from param_facts.toml — rerun \
                 `cargo xtask mine-param-facts && cargo xtask gen-catalog`; until then \
                 nothing below says anything about it"
            );
        }
    }

    /// **The by-ref precondition, made real.** The fold seam passes arguments by
    /// value, so a callee's by-ref write is lost. That is sound only because
    /// ADR-0077's `out_params` seeding invalidates the argument independently —
    /// `$n = 'x'; str_replace('a', 'b', 'aa', $n)` folds the result and widens
    /// `$n`, which is coarser than PHP's `2` and never wrong. The rule that
    /// makes it sound is therefore: **every by-ref position of a foldable name
    /// is declared**, and here the engine says which positions those are.
    #[test]
    fn every_foldable_names_by_ref_positions_are_declared() {
        for name in PORTABLE.iter().chain(REFUSED).chain(UNVERIFIED) {
            let Some(facts) = param_facts(name) else { continue };
            let declared: &[usize] = out_params(name).unwrap_or(&[]);
            assert_eq!(
                facts.by_ref, declared,
                "{name} folds, and the engine's arginfo disagrees with its `out_params` row: \
                 arginfo says {:?}, the catalog says {declared:?}. A by-ref position with no \
                 row is written by the real call and never invalidated here.",
                facts.by_ref
            );
        }
    }

    /// A row that names a position the engine does not have by-ref would
    /// invalidate a variable PHP never writes — wrong in the other direction,
    /// and just as much a defect. Checked over every mined name, so it also
    /// covers rows for names that are not foldable.
    #[test]
    fn no_out_param_row_claims_a_position_the_engine_denies() {
        // A row, where present, must match. ABSENCE is legal and deliberate:
        // ADR-0077 §3 restricts the table to the fixed positional refs the
        // analysis needs, and 98 by-ref-bearing builtins carry no row on
        // purpose. Requiring one for each would be 98 new claims about names
        // nothing asks about — a different decision, and not this test's.
        //
        // A row on a name the engine gives no by-ref parameter at all is still
        // caught, because that name now has a row too, with an empty `by_ref`.
        for (name, facts) in param_facts_generated::PARAM_FACTS {
            let Some(declared) = out_params(name) else { continue };
            assert_eq!(
                declared, facts.by_ref,
                "{name}'s `out_params` row is {declared:?}, the engine's arginfo is {:?}",
                facts.by_ref
            );
        }

    }

    /// **Every by-value claim, at every position, countersigned by the engine.**
    ///
    /// `by_value_arg` is the predicate consumers ask before keeping a
    /// variable's fact across a call: `Some(true)` says the callee cannot write
    /// through that argument. It answers from two hand-maintained sources — a
    /// certified-extra list, and `out_params` for everything foldable — and
    /// until this table existed nothing could contradict either. A `Some(true)`
    /// at a position the engine declares `&$` means the call writes through an
    /// argument while the analysis carries the old value forward, which is a
    /// wrong fact rather than a missing one.
    ///
    /// Positional, because the predicate is: `preg_match_all` is by value at 0
    /// and 1 and by reference at 2, and a whole-name reading of it would be
    /// both wrong and vacuous.
    #[test]
    fn every_by_value_claim_matches_the_engine_at_that_position() {
        let mut claims = 0usize;
        for (name, facts) in param_facts_generated::PARAM_FACTS {
            for position in 0..facts.params.len() {
                let by_ref = facts.by_ref.contains(&position);
                match by_value_arg(name, position) {
                    // No claim at all: nothing to contradict.
                    None => {}
                    Some(true) => {
                        claims += 1;
                        assert!(
                            !by_ref,
                            "{name} is certified by value at {position} and the engine declares \
                             it `&$`: a caller would keep a fact the call overwrites"
                        );
                    }
                    Some(false) => {
                        claims += 1;
                        assert!(
                            by_ref,
                            "{name} is claimed by REFERENCE at {position} and the engine declares \
                             it by value: the caller drops a fact the call cannot touch"
                        );
                    }
                }
            }
        }
        assert!(claims > 200, "the predicate should answer widely, saw {claims} claims");
    }

    /// A foldable name with a **variadic tail the engine types `mixed`** is the
    /// one shape neither parameter table can rule on: `array_udiff` hides its
    /// comparator exactly there, and no declared type gives it away.
    ///
    /// Such a name may fold only if [`variadic_tail_is_data`] argues the tail
    /// carries values — the same predicate the seam's shape gate consults, so
    /// the catalog and the seam cannot disagree about which names are argued.
    /// (An earlier revision kept the list here, privately, which made two
    /// sources of truth for one claim: the disease this whole slice is about.)
    #[test]
    fn a_variadic_mixed_tail_on_a_foldable_name_is_argued_for() {
        for name in PORTABLE.iter().chain(REFUSED).chain(UNVERIFIED) {
            let Some(facts) = param_facts(name) else { continue };
            let untyped_tail = facts
                .variadic
                .iter()
                .any(|&i| facts.params.get(i).is_some_and(|t| *t == "mixed"));
            if !untyped_tail {
                continue;
            }
            assert!(
                variadic_tail_is_data(name),
                "{name} folds and takes an untyped variadic tail, which is where the \
                 `array_udiff` family hides its comparator. Say why this one is data."
            );
        }
        // Not vacuous in either direction: one foldable name has such a tail and
        // is argued, and the family the rule exists for is neither argued nor
        // foldable.
        assert!(variadic_tail_is_data("sprintf") && foldable("sprintf"));
        for name in ["array_udiff", "array_uintersect", "array_diff_ukey"] {
            assert!(!variadic_tail_is_data(name), "{name} hides a comparator in its tail");
            assert!(!foldable(name), "{name} is not on the allowlist");
        }
    }

    /// The third callback shape, and the only one that is a **list**.
    ///
    /// `preg_replace_callback_array` takes `[pattern => callback, …]`: arginfo
    /// says `array` and stops, because "array of callables" is not a type PHP
    /// declares. So no mechanical rule can find it — not the `callable` column,
    /// not `invocation_shape` (these are array *values*, not a positional
    /// argument), not the untyped-variadic-tail rule (the parameter is neither).
    ///
    /// The row is the claim, and this pins both halves of it: the name is
    /// curated, and it is not on the folding allowlist — so the seam's refusal
    /// is defence for a future admission rather than something load-bearing
    /// today, which is exactly the posture the other two shapes have.
    #[test]
    fn the_array_of_callables_is_curated_and_not_admitted() {
        assert_eq!(callables_in_array_param("preg_replace_callback_array"), Some(0));
        assert_eq!(callables_in_array_param("PREG_REPLACE_CALLBACK_ARRAY"), Some(0));
        assert!(!foldable("preg_replace_callback_array"));
        // Not a blanket rule about array parameters: the names that take an
        // array of VALUES are untouched, or `count`/`implode` would stop folding.
        for name in ["count", "implode", "array_merge", "array_filter"] {
            assert_eq!(callables_in_array_param(name), None, "{name} takes values, not callees");
        }
        // …and every foldable name is clear of it, which is what lets the seam's
        // rule cost nothing today.
        for name in PORTABLE.iter().chain(REFUSED).chain(UNVERIFIED) {
            assert_eq!(callables_in_array_param(name), None, "{name} folds and carries callees");
        }
    }

    /// Every `invocation_shape` row names a position the engine declares
    /// callable. A row pointing at the wrong index would make the effects and
    /// throws passes read the wrong argument as the callback.
    #[test]
    fn every_invocation_shape_row_is_a_declared_callable_position() {
        for (name, facts) in param_facts_generated::PARAM_FACTS {
            let Some(shape) = invocation_shape(name) else { continue };
            assert!(
                facts.callable.contains(&shape.callback_param),
                "{name}'s invocation_shape names position {}, and the engine declares callables \
                 at {:?}",
                shape.callback_param,
                facts.callable
            );
        }
    }

    /// …and the other direction: a name the engine says takes a callable is
    /// either rowed or **named here as not invoking during the call**. The list
    /// is closed, so a new callable-bearing builtin cannot arrive unexamined —
    /// which is the completeness `no_foldable_name_invokes_a_callback` could
    /// never claim on its own.
    #[test]
    fn every_declared_callable_builtin_is_rowed_or_excluded() {
        /// Names that take a callable and get no `invocation_shape` row,
        /// grouped by why. ADR-0033's "deliberate exclusions" paragraph is the
        /// prose version; this is the enforced list.
        const NOT_INVOKED_HERE: &[&str] = &[
            // Registration: the callable is stored and invoked later, by the
            // engine and not by this call, so there is no call-site effect to
            // attribute (ADR-0033).
            "set_error_handler",
            "set_exception_handler",
            "spl_autoload_register",
            "spl_autoload_unregister",
            "register_tick_function",
            "unregister_tick_function",
            "header_register_callback",
            "readline_callback_handler_install",
            "readline_completion_function",
            "libxml_set_external_entity_loader",
            "ldap_set_rebind_proc",
            "session_set_save_handler",
            "opcache_jit_blacklist",
            "xml_set_character_data_handler",
            "xml_set_default_handler",
            "xml_set_element_handler",
            "xml_set_end_namespace_decl_handler",
            "xml_set_external_entity_ref_handler",
            "xml_set_notation_decl_handler",
            "xml_set_processing_instruction_handler",
            "xml_set_start_namespace_decl_handler",
            "xml_set_unparsed_entity_decl_handler",
            // Immediate, and unrowed only because no consumer needs the shape
            // yet — the callback's arguments are the forwarded arguments, which
            // `ArgSource` has no spelling for.
            "forward_static_call",
            "forward_static_call_array",
            // Immediate, extension-scoped: the replacement callback runs during
            // the call. Rowing it is a `mbstring` slice of its own.
            "mb_ereg_replace_callback",
        ];
        for (name, facts) in param_facts_generated::PARAM_FACTS {
            if facts.callable.is_empty() || invocation_shape(name).is_some() {
                continue;
            }
            assert!(
                NOT_INVOKED_HERE.contains(name),
                "{name} declares a callable at {:?} with no `invocation_shape` row and no entry \
                 in NOT_INVOKED_HERE — say which it is",
                facts.callable
            );
        }
    }

    #[test]
    fn variadic_by_ref_builtins_are_deliberately_absent() {
        for f in ["sscanf", "fscanf", "array_multisort", "extract"] {
            assert_eq!(out_params(f), None, "{f} has no positional out-param row");
        }
    }

    #[test]
    fn by_value_arg_reads_the_out_param_row_positionally() {
        assert_eq!(by_value_arg("preg_match", 0), Some(true));
        assert_eq!(by_value_arg("preg_match", 1), Some(true), "$subject is by value");
        assert_eq!(by_value_arg("preg_match", 2), Some(false), "$matches is by ref");
        // `str_replace(..., $subject, int &$count = null)` — 3, not 2.
        assert_eq!(by_value_arg("str_replace", 2), Some(true));
        assert_eq!(by_value_arg("str_replace", 3), Some(false));
        assert_eq!(by_value_arg("array_pop", 0), Some(false));
        assert_eq!(by_value_arg("sort", 0), Some(false));
        assert_eq!(by_value_arg("usort", 1), Some(true), "the comparator is by value");
        assert_eq!(by_value_arg("PREG_MATCH", 2), Some(false));
    }

    #[test]
    fn by_value_arg_certifies_the_rowless_names_positively() {
        for f in ["trim", "ltrim", "rtrim", "sprintf", "implode", "strlen", "in_array"] {
            assert_eq!(by_value_arg(f, 0), Some(true), "{f} is certified by value");
            assert_eq!(by_value_arg(f, 1), Some(true), "{f} argument 1 too");
        }
        for f in ["chop", "join", "sizeof", "array_first", "array_last", "current", "key",
                  "array_values", "array_keys", "array_flip", "array_reverse",
                  "array_key_first", "array_key_last", "array_slice"] {
            assert_eq!(by_value_arg(f, 0), Some(true), "{f} is certified by value");
        }
        // `array_slice` is by value at every position, `array_splice` writes.
        for p in 0..4 {
            assert_eq!(by_value_arg("array_slice", p), Some(true), "array_slice position {p}");
        }
        assert_eq!(by_value_arg("array_splice", 0), Some(false), "array_splice is by ref");
    }

    /// Issue #536: the presence/list predicates are certified per NAME, so the
    /// KEY position answers `true` as much as the array does — an uncertified
    /// name made `array_key_exists($key, $a);` forget `$key`. The callback
    /// family stays uncertified, deliberately.
    #[test]
    fn by_value_arg_certifies_the_array_presence_predicates() {
        for f in ["array_key_exists", "key_exists"] {
            for p in 0..2 {
                assert_eq!(by_value_arg(f, p), Some(true), "{f} position {p} is by value");
            }
        }
        assert_eq!(by_value_arg("array_is_list", 0), Some(true));
        for f in ["array_all", "array_any"] {
            assert_eq!(by_value_arg(f, 1), None, "{f} takes a callback; nothing is certified");
        }
    }

    /// Issue #559: the DR2 family, certified per NAME so the statement
    /// position answers what guard position always assumed. None becomes
    /// foldable — the fold allowlist is about the RESULT, and stays as it was.
    #[test]
    fn by_value_arg_certifies_the_type_predicates() {
        for f in ["is_string", "is_int", "is_integer", "is_long", "is_float", "is_double",
                  "is_bool", "is_array", "is_null", "is_object", "is_scalar", "is_numeric",
                  "is_iterable", "is_countable"] {
            assert_eq!(by_value_arg(f, 0), Some(true), "{f} is by value");
            assert!(!foldable(f), "{f} must NOT become foldable");
        }
        // `is_callable` is the family's rowed member: `&$callable_name` sits at
        // position 2, so the row answers positionally like `preg_match`'s.
        assert_eq!(by_value_arg("is_callable", 0), Some(true));
        assert_eq!(by_value_arg("is_callable", 1), Some(true), "$syntax_only is by value");
        assert_eq!(by_value_arg("is_callable", 2), Some(false), "$callable_name is by ref");
        assert!(!foldable("is_callable"));
    }

    /// Issue #569: the class-reflection family, certified per NAME. The option
    /// flags are the point — `is_a($x, $c, true)` and `is_subclass_of($x, $c,
    /// false)` change what the call ANSWERS and not whether it writes, so every
    /// position is by value at every arity.
    #[test]
    fn by_value_arg_certifies_the_class_reflection_family() {
        for f in ["get_class", "get_parent_class", "get_debug_type", "gettype",
                  "spl_object_id", "spl_object_hash"] {
            assert_eq!(by_value_arg(f, 0), Some(true), "{f} is by value");
        }
        // Certification is about the ARGUMENTS; the fold allowlist is about the
        // RESULT, and the two answer independently. `gettype` was already
        // foldable — a pure function of its argument's type — while the object
        // identity ones are not, and neither fact moved here.
        assert!(foldable("gettype"));
        for f in ["get_class", "get_parent_class", "get_debug_type",
                  "spl_object_id", "spl_object_hash"] {
            assert!(!foldable(f), "{f} must NOT become foldable");
        }
        // The two that carry an option flag: subject, class, and the flag.
        for f in ["is_a", "is_subclass_of"] {
            for p in 0..3 {
                assert_eq!(by_value_arg(f, p), Some(true), "{f} position {p} is by value");
            }
            assert!(!foldable(f), "{f} must NOT become foldable");
        }
    }

    /// Issue #575: the rest of the pure-question population, measured against
    /// PHPStan's type-specifying set. None is foldable — a locale, an
    /// autoloader or the runtime's loaded set decides the RESULT — and that
    /// says nothing about ARGUMENT reachability, which is the whole point of
    /// keeping the two questions apart.
    #[test]
    fn by_value_arg_certifies_the_remaining_pure_questions() {
        for f in ["ctype_alnum", "ctype_alpha", "ctype_cntrl", "ctype_digit", "ctype_graph",
                  "ctype_lower", "ctype_print", "ctype_punct", "ctype_space", "ctype_upper",
                  "ctype_xdigit", "class_exists", "interface_exists", "enum_exists",
                  "trait_exists", "function_exists", "method_exists", "property_exists",
                  "defined"] {
            assert_eq!(by_value_arg(f, 0), Some(true), "{f} is by value");
            assert!(!foldable(f), "{f} must NOT become foldable");
        }
        // The option flags: `class_exists($c, $autoload)` and the `*_exists`
        // siblings carry one, and it is by value like everything else.
        for f in ["class_exists", "interface_exists", "enum_exists", "trait_exists"] {
            assert_eq!(by_value_arg(f, 1), Some(true), "{f}'s $autoload is by value");
        }
        // `array_search`: needle, haystack, strict flag.
        for p in 0..3 {
            assert_eq!(by_value_arg("array_search", p), Some(true), "array_search position {p}");
        }
        // The string questions of the same measurement needed no row: the
        // folding allowlist already certifies them.
        for f in ["str_contains", "str_starts_with", "str_ends_with", "strlen", "in_array"] {
            assert_eq!(by_value_arg(f, 0), Some(true), "{f} is by value");
            assert!(foldable(f), "{f} is certified through the allowlist");
        }
    }

    /// Issue #41 string-producer family: certified per NAME, so every
    /// position answers `true`, including optional ones like `vsprintf`'s
    /// `$values`.
    #[test]
    fn by_value_arg_certifies_the_string_producer_family() {
        for f in ["addcslashes", "escapeshellarg", "escapeshellcmd", "htmlspecialchars",
                  "htmlentities", "vsprintf"] {
            for p in 0..4 {
                assert_eq!(by_value_arg(f, p), Some(true), "{f} position {p} is by value");
            }
            assert_eq!(by_value_arg(&f.to_uppercase(), 0), Some(true), "{f} folds case");
        }
        // `str_replace` stays the family's rowed member at position 3.
        assert_eq!(by_value_arg("str_replace", 2), Some(true));
        assert_eq!(by_value_arg("str_replace", 3), Some(false));
    }

    /// `mb_*`: certified for **argument** semantics while staying outside the
    /// fold allowlist, which is about the *result* — the two answers disagree.
    #[test]
    fn the_mb_family_is_by_value_without_becoming_foldable() {
        for f in ["mb_strtolower", "mb_strtoupper", "mb_substr", "mb_strlen", "mb_convert_case",
                  "mb_str_split", "mb_str_pad", "mb_strpos", "mb_convert_encoding", "mb_trim"] {
            assert_eq!(by_value_arg(f, 0), Some(true), "{f} is by value");
            assert!(!foldable(f), "{f} must NOT become foldable");
        }
        // `mb_internal_encoding(?string $encoding = null)` was the family's
        // uncertified member, on the grounds that it writes process-global
        // state. The mined table (issue #637) certifies it, and that is the
        // right answer for the question this predicate asks: a global write is
        // an EFFECT, and the effect lane keeps it — the ARGUMENT is a copied
        // `?string` no call can write through.
        assert_eq!(by_value_arg("mb_internal_encoding", 0), Some(true));
        assert!(!foldable("mb_internal_encoding"), "the RESULT is still not foldable");
    }

    /// Issue #40: the arithmetic scalar-union family is certified per NAME, so
    /// the variadic tail answers `true` as much as the first operand does —
    /// `min($a, $b, $c)` keeps all three. None of them becomes foldable: the
    /// machine word decides their results, which is a different question.
    #[test]
    fn by_value_arg_certifies_the_arithmetic_scalar_union_family() {
        for f in ["min", "max", "pow", "array_sum", "array_product"] {
            for p in 0..4 {
                assert_eq!(by_value_arg(f, p), Some(true), "{f} position {p} is by value");
            }
            assert_eq!(by_value_arg(&f.to_uppercase(), 0), Some(true), "{f} folds case");
            assert!(!foldable(f), "{f} must NOT become foldable");
        }
        // `abs` and the rounding family are the same wave's names, certified
        // through the folding allowlist rather than by a row here.
        for f in ["abs", "intdiv", "round", "floor", "ceil"] {
            assert_eq!(by_value_arg(f, 0), Some(true), "{f} is certified by value");
            assert!(foldable(f), "{f} is certified through the allowlist");
        }
    }

    /// Issue #597: `filter_var`'s three parameters are by value, so a scope may
    /// read the same variable through it as many times as it likes. It does not
    /// become foldable, and the family's array-answering names stay uncertified.
    #[test]
    fn by_value_arg_certifies_filter_var_and_not_its_family() {
        for p in 0..3 {
            assert_eq!(by_value_arg("filter_var", p), Some(true), "filter_var position {p}");
        }
        assert_eq!(by_value_arg("FILTER_VAR", 0), Some(true), "filter_var folds case");
        assert!(!foldable("filter_var"), "filter_var must NOT become foldable");
        // The family's array-answering names were left uncertified by hand,
        // on the belief that `filter_input_array` carries a `&$result`. The
        // engine's arginfo says otherwise — `(int $type, array|int $options,
        // bool $add_empty)`, nothing by reference — and the mined table (issue
        // #637) certifies all three. This is the correction that motivates
        // mining: a hand list records a belief, and only the engine can
        // contradict it.
        for f in ["filter_var_array", "filter_input", "filter_input_array"] {
            assert_eq!(by_value_arg(f, 0), Some(true), "{f} is by value per arginfo");
            assert!(param_facts(f).is_some_and(|p| p.by_ref.is_empty()), "{f} has no `&$`");
        }
    }

    #[test]
    fn by_value_arg_declines_every_name_it_has_not_certified() {
        for f in ["sscanf", "fscanf", "array_multisort", "extract", "parse_str", "exec",
                  "my_helper", "some_unknown_function"] {
            assert_eq!(by_value_arg(f, 0), None, "{f} is not certified");
            assert_eq!(by_value_arg(f, 1), None, "{f} is not certified at any position");
        }
    }

    // ---- The mined by-value arm (issue #637) ----

    /// The three families issue #637 measured, name for name — the corpus rows
    /// it attributes to the forgetting floor were `strstr` 35, `mb_strstr` 11,
    /// `dir` 10, `strrchr` 10 and roughly forty file-family builtins at two
    /// rows each, none of which any hand list had reached.
    #[test]
    fn the_mined_table_certifies_the_measured_families() {
        // A. the string-search family.
        for f in ["strstr", "stristr", "strchr", "strrchr", "strpbrk", "mb_strstr", "mb_strrchr",
                  "mb_stristr", "substr_compare"] {
            assert_eq!(by_value_arg(f, 0), Some(true), "{f} takes its haystack by value");
            assert_eq!(by_value_arg(f, 1), Some(true), "{f} takes its needle by value");
        }
        // B. the filesystem-predicate family, including the issue's witness
        // `if (rmdir($s))`.
        for f in ["dir", "opendir", "scandir", "chdir", "mkdir", "rmdir", "touch", "unlink",
                  "stat", "lstat", "readlink", "fopen", "file", "readfile", "linkinfo",
                  "fileatime", "filectime", "filegroup", "fileinode", "filemtime", "fileowner",
                  "fileperms", "filesize", "filetype"] {
            assert_eq!(by_value_arg(f, 0), Some(true), "{f} takes its path by value");
        }
        // C. the remainder.
        for f in ["fnmatch", "json_validate"] {
            assert_eq!(by_value_arg(f, 0), Some(true), "{f} is by value");
        }
        // Certification is about ARGUMENTS. None of these becomes foldable —
        // the filesystem ones carry an `io` color and keep it.
        assert!(!foldable("rmdir") && !foldable("strstr"));
        assert_eq!(effect_labels("rmdir"), Some(&["io"][..]));
    }

    /// The arm is a **reading** of the mined table, so its population is that
    /// table's — and a regeneration that lost rows, or a build mined without
    /// its extensions, would show up here as a collapse rather than as silent
    /// forgetting. The floor is loose on purpose: it is a rot tripwire, not a
    /// transcription of the count.
    #[test]
    fn the_mined_arm_answers_for_most_of_the_engines_function_set() {
        let certified = param_facts_generated::PARAM_FACTS
            .iter()
            .filter(|(name, _)| super::mined_all_by_value(name))
            .count();
        assert!(
            certified > 1_800,
            "only {certified} internal names certify by value — the mined table looks \
             truncated; rerun `cargo xtask mine-param-facts && cargo xtask gen-catalog`"
        );
        // …and it is not a blanket `true`: the exclusions below keep a real
        // population out.
        assert!(certified < param_facts_generated::PARAM_FACTS.len());
    }

    /// **A by-ref parameter is never certified by this arm, rowed or not.**
    /// The arm invents no [`out_params`] row: a name with any `&$` keeps
    /// answering from the row it has, or keeps answering `None` when it has
    /// none — which is what leaves the variadic-by-ref family exactly where
    /// ADR-0070 §2.1 put it.
    #[test]
    fn a_mined_by_ref_name_is_never_certified_by_the_mined_arm() {
        for (name, facts) in param_facts_generated::PARAM_FACTS {
            if facts.by_ref.is_empty() {
                continue;
            }
            assert!(
                !super::mined_all_by_value(name),
                "{name} declares `&$` at {:?} and the mined arm certified it",
                facts.by_ref
            );
        }
        // The named members, spelled out: an unrowed by-ref name stays unknown,
        // and a rowed one still answers its row positionally.
        for f in ["sscanf", "fscanf", "array_multisort", "extract", "parse_str", "exec"] {
            assert_eq!(by_value_arg(f, 0), None, "{f} keeps the forgetting floor");
        }
        assert_eq!(by_value_arg("preg_match", 1), Some(true), "the subject is still by value");
        assert_eq!(by_value_arg("preg_match", 2), Some(false), "$matches is still by reference");
    }

    /// A builtin that hands an argument to a **userland callback** re-opens the
    /// route ADR-0070 §2.3 closes with the callee's poison flag: the callback's
    /// own body may reach a caller local through `global`, and arginfo says
    /// nothing about that. The mined arm therefore declines every callable
    /// carrier — declared, rowed as an invoker, or hidden in an untyped
    /// variadic tail.
    #[test]
    fn the_mined_arm_declines_a_callback_carrier() {
        for f in ["array_all", "array_any", "array_udiff", "array_uintersect",
                  "array_diff_ukey", "call_user_func", "call_user_func_array",
                  "set_error_handler", "spl_autoload_register"] {
            assert!(!super::mined_all_by_value(f), "{f} carries a callee");
        }
        // The exclusion is not a blanket refusal of variadic tails: an argued
        // one (`sprintf`'s values are rendered BY the format string) certifies.
        assert!(super::variadic_tail_is_data("vsprintf"));
        assert_eq!(by_value_arg("sprintf", 3), Some(true));
    }

    /// Issue #705: the family the carrier rule could see only half of.
    ///
    /// `ob_start(mixed $callback)`, `pcntl_signal(int, mixed $handler)` and
    /// `assert(mixed $assertion)` hand the engine a callee at a parameter
    /// arginfo types `mixed` — the same word it uses for an ordinary value —
    /// while `register_shutdown_function`, the same Deferred family, was caught
    /// because the effects pass happened to row it in `invocation_shape`. Three
    /// certified and one did not, and nothing about the *rule* distinguished
    /// them; only which table someone had reached for.
    ///
    /// The asymmetry is what this pins. No wrong fact was produced by the old
    /// answer — the callback runs at flush, signal or assertion-failure time
    /// and the later trigger carries no read of the variable — so this is the
    /// membership rule agreeing with its own statement rather than a fix for a
    /// finding.
    #[test]
    fn the_deferred_mixed_callbacks_are_carriers_like_their_family() {
        for f in ["ob_start", "pcntl_signal", "assert", "register_shutdown_function"] {
            assert!(!super::mined_all_by_value(f), "{f} stores a callee for later");
            assert!(!super::callback_carriers(f).is_empty(), "{f} carries a callee");
        }
        // The three are invisible to every mechanical route — which is why they
        // needed a curated one. Each declares its callback `mixed` and nothing
        // else in the signature gives it away.
        for (f, position) in [("ob_start", 0), ("pcntl_signal", 1), ("assert", 0)] {
            let facts = param_facts(f).expect("mined");
            assert!(facts.callable.is_empty(), "{f}'s callback is not declared callable");
            assert_eq!(facts.params[position], "mixed", "{f} types the position mixed");
            assert_eq!(invocation_shape(f), None, "{f} has no curated invocation row");
            assert_eq!(
                super::callback_carriers(f).deferred_mixed,
                Some(position),
                "{f} carries its callee at {position}"
            );
        }
        // And the certification they lose is real: the position answered
        // `Some(true)` before the rule learned about them.
        assert_eq!(by_value_arg("ob_start", 0), None);
        assert_eq!(by_value_arg("pcntl_signal", 1), None);
    }

    /// [`super::callback_carriers`] reads ONE untyped variadic position, and
    /// that is exact rather than a first-of-several: arginfo has no way to
    /// spell a second variadic, so no mined row carries one.
    ///
    /// Stated as a test because it is an assumption about generated data. A
    /// regeneration that somehow produced two would otherwise make the tail
    /// route silently cover only the first.
    #[test]
    fn a_mined_row_has_at_most_one_variadic() {
        for (name, facts) in param_facts_generated::PARAM_FACTS {
            assert!(facts.variadic.len() <= 1, "{name} declares {:?}", facts.variadic);
        }
    }

    /// The two independent witnesses of "this position is a callback" agree
    /// today: every [`invocation_shape`] row's position is also declared
    /// `callable` in the engine's own arginfo.
    ///
    /// So the [`CarrierShape::Invoked`] route sees no name the `Declared` route
    /// misses, and deleting it would change no verdict. It stays because the
    /// agreement is a *finding*, not a guarantee — a curated row for a position
    /// arginfo types `mixed` is exactly what issue #705 found three of, and the
    /// next one lands here as a failure rather than as silent folding.
    #[test]
    fn the_invocation_rows_are_all_declared_callable() {
        for (name, facts) in param_facts_generated::PARAM_FACTS {
            let Some(shape) = invocation_shape(name) else { continue };
            assert!(
                facts.callable.contains(&shape.callback_param),
                "{name} is rowed as invoking parameter {} and arginfo types it {:?}: the \
                 `Invoked` route is now load-bearing and needs its own case in the fold \
                 seam's `every_route_is_the_only_one_that_sees_its_name`",
                shape.callback_param,
                facts.params.get(shape.callback_param)
            );
        }
    }

    /// A name the mining build never had is not a by-value statement — the
    /// forgetting floor, unchanged, for userland and vendor names alike.
    #[test]
    fn an_unmined_name_is_still_unknown_to_the_mined_arm() {
        for f in ["my_helper", "some_unknown_function", "Acme\\strstr"] {
            assert!(!param_facts_mined(f), "{f} must not be in the mined table");
            assert!(!super::mined_all_by_value(f));
            assert_eq!(by_value_arg(f, 0), None, "{f} is not certified");
        }
    }

    #[test]
    fn the_two_catalog_axes_are_independent() {
        assert_eq!(effect_labels("shuffle"), Some(&["nondeterministic.random"][..]));
        assert_eq!(out_params("shuffle"), Some(&[0][..]));
        assert_eq!(out_params("rand"), None);
        // A by-ref row is not an effect color: `similar_text` writes argument 2
        // and touches nothing global. (`preg_match` used to be the example here
        // and stopped being one when issue #382 admitted it — a foldable name is
        // catalogued-PURE, `Some(&[])`, not uncatalogued — and it reads the locale's
        // tables since ADR-0101 §3.10.)
        assert_eq!(out_params("similar_text"), Some(&[2][..]));
        assert_eq!(effect_labels("similar_text"), None);
        assert_eq!(effect_labels("preg_match"), Some(&["reads-global.locale"][..]));
        assert_eq!(effect_labels("preg_quote"), Some(&[][..]), "foldable and compiling nothing");
    }

    #[test]
    fn new_effect_labels_color_the_mined_functions() {
        assert_eq!(effect_labels("pcntl_signal"), Some(&["io.process.signal"][..]));
        assert_eq!(effect_labels("posix_kill"), Some(&["io.process.signal"][..]));
        assert_eq!(effect_labels("header"), Some(&["writes-global.headers"][..]));
        assert_eq!(effect_labels("setcookie"), Some(&["writes-global.headers"][..]));
        assert_eq!(effect_labels("sleep"), Some(&["sleep"][..]));
        assert_eq!(effect_labels("usleep"), Some(&["sleep"][..]));
        assert_eq!(effect_labels("shmop_write"), Some(&["io.process.ipc"][..]));
        assert_eq!(
            effect_labels("session_start"),
            Some(&["io.files.write", "writes-global"][..])
        );
    }

    /// ADR-0083 rows closing the read-and-relay false-negative gap: before, a
    /// body whose only statement was `readfile($p)`/`system($cmd)` carried no
    /// output component.
    #[test]
    fn relaying_builtins_carry_their_output_component() {
        assert_eq!(effect_labels("readfile"), Some(&["io"][..]));
        assert_eq!(effect_labels("fpassthru"), Some(&["io"][..]));
        assert_eq!(
            super::narrowed_stream_labels("readfile", Some(Literal("/tmp/x")), None),
            Some(vec!["io.files.read", "io.output.buffer"])
        );
        assert_eq!(effect_labels("system"), Some(&["io.process", "io.output"][..]));
        assert_eq!(effect_labels("passthru"), Some(&["io.process", "io.output"][..]));
        assert_eq!(effect_labels("curl_exec"), Some(&["io.network", "io.output"][..]));
        assert_eq!(
            failure_arms("curl_exec"),
            Some(FailureArms::Causes(&[FailureCause::Environment]))
        );
        // The OB flush pair writes through the buffer like `echo` does.
        assert_eq!(effect_labels("flush"), Some(&["io.output.buffer"][..]));
        assert_eq!(effect_labels("ob_flush"), Some(&["io.output.buffer"][..]));
        // Return-mode (issue #352): the two dumpers that have one narrow to the precision read
        // alone at a call site that proves it (the output label goes, ADR-0101 §3.15), and to
        // nothing anywhere else.
        for name in ["print_r", "var_export", "PRINT_R"] {
            let precision = &["reads-global.precision"][..];
            assert_eq!(super::narrowed_output_labels(name, true), Some(precision));
            assert_eq!(super::narrowed_output_labels(name, false), None);
        }
        for name in ["var_dump", "printf", "vprintf", "flush", "ob_flush", "echo"] {
            assert_eq!(super::narrowed_output_labels(name, true), None, "{name} has no return mode");
        }
        // `ob_start`/`ob_get_clean` stay uncatalogued: unknown-effect widening is
        // the sound default until masking exists (ADR-0083, deferred).
        assert_eq!(effect_labels("ob_start"), None);
        assert_eq!(effect_labels("ob_get_clean"), None);
        // `fwrite`'s destination narrowing is no longer deferred (issue #318):
        // arg-blind it is `io`, and a `STDOUT` argument proves the OB-unmaskable
        // process fd ADR-0083 named the label for.
        assert_eq!(effect_labels("fwrite"), Some(&["io"][..]));
        assert_eq!(
            super::narrowed_stream_labels("fwrite", Some(Constant("STDOUT")), None),
            Some(vec!["io.output.stdout"])
        );
    }

    // ---- issue #318: argument-dependent narrowing of the stream rows ---------

    use super::StreamTarget::{Constant, Literal};
    use super::narrowed_stream_labels as narrowed;

    #[test]
    fn a_literal_local_path_narrows_to_the_rows_own_direction() {
        // The positive control the whole widening rests on: ordinary code keeps
        // the precise label it had before the row moved to `io`.
        assert_eq!(narrowed("file_get_contents", Some(Literal("/etc/passwd")), None), Some(vec!["io.files.read"]));
        assert_eq!(narrowed("file_put_contents", Some(Literal("out.txt")), None), Some(vec!["io.files.write"]));
        // Relative, dot-prefixed and Windows-flavored spellings are all paths.
        assert_eq!(narrowed("file_get_contents", Some(Literal("./cfg/app.ini")), None), Some(vec!["io.files.read"]));
        assert_eq!(narrowed("file_get_contents", Some(Literal("C:\\tmp\\x")), None), Some(vec!["io.files.read"]));
        // A path that merely CONTAINS `://` is still a path — the scheme grammar
        // rejects the slashes before it.
        assert_eq!(narrowed("file_get_contents", Some(Literal("/var/log/http://odd")), None), Some(vec!["io.files.read"]));
        assert_eq!(narrowed("File_Get_Contents", Some(Literal("/x")), None), Some(vec!["io.files.read"]));
    }

    #[test]
    fn a_url_scheme_narrows_off_the_filesystem_entirely() {
        assert_eq!(narrowed("file_get_contents", Some(Literal("https://example.com/r")), None), Some(vec!["io.network.http"]));
        assert_eq!(narrowed("file_get_contents", Some(Literal("HTTP://example.com")), None), Some(vec!["io.network.http"]));
        assert_eq!(narrowed("file_put_contents", Some(Literal("ftp://h/f")), None), Some(vec!["io.network"]));
        assert_eq!(narrowed("file_get_contents", Some(Literal("ssh2.sftp://h/f")), None), Some(vec!["io.network"]));
        assert_eq!(narrowed("fopen", Some(Literal("tcp://h:9000")), Some(Literal("r"))), Some(vec!["io.network"]));
        // Domain sockets are cross-process state, not network transport.
        assert_eq!(narrowed("fopen", Some(Literal("unix:///tmp/s.sock")), Some(Literal("r"))), Some(vec!["io.process.ipc"]));
        assert_eq!(narrowed("fopen", Some(Literal("udg:///tmp/s.sock")), Some(Literal("r"))), Some(vec!["io.process.ipc"]));
        assert_eq!(narrowed("fopen", Some(Literal("expect://ls")), Some(Literal("r"))), Some(vec!["io.process"]));
        assert_eq!(narrowed("file_get_contents", Some(Literal("compress.zlib:///tmp/a.gz")), None), Some(vec!["io.files.read"]));
        assert_eq!(narrowed("file_get_contents", Some(Literal("phar:///app.phar/x")), None), Some(vec!["io.files.read"]));
        assert_eq!(narrowed("file_get_contents", Some(Literal("file:///etc/hosts")), None), Some(vec!["io.files.read"]));
    }

    #[test]
    fn the_php_pseudo_streams_name_their_channel() {
        assert_eq!(narrowed("file_put_contents", Some(Literal("php://output")), None), Some(vec!["io.output.buffer"]));
        assert_eq!(narrowed("file_put_contents", Some(Literal("php://stdout")), None), Some(vec!["io.output.stdout"]));
        assert_eq!(narrowed("file_put_contents", Some(Literal("php://stderr")), None), Some(vec!["io.output.stderr"]));
        assert_eq!(narrowed("file_get_contents", Some(Literal("php://input")), None), Some(vec!["io.input"]));
        assert_eq!(narrowed("file_get_contents", Some(Literal("php://stdin")), None), Some(vec!["io.input"]));
        let memory = narrowed("file_get_contents", Some(Literal("php://memory")), None);
        assert_eq!(memory, Some(vec![]));
        let data = narrowed("file_get_contents", Some(Literal("data://text/plain,hi")), None);
        assert_eq!(data, Some(vec![]));
        // `php://temp` spills to a real file past its threshold.
        assert_eq!(narrowed("fopen", Some(Literal("php://temp")), Some(Literal("w"))), Some(vec!["io.files.write"]));
        assert_eq!(narrowed("fopen", Some(Literal("php://temp/maxmemory:1024")), Some(Literal("w"))), Some(vec!["io.files.write"]));
        assert_eq!(narrowed("file_put_contents", Some(Literal("PHP://StdOut")), None), Some(vec!["io.output.stdout"]));
        assert_eq!(narrowed("fopen", Some(Literal("php://fd/3")), Some(Literal("r"))), None);
    }

    #[test]
    fn a_filter_chain_resolves_its_resource_exactly_one_step() {
        assert_eq!(
            narrowed("file_get_contents", Some(Literal("php://filter/read=convert.base64-encode/resource=https://example.com/r")), None),
            Some(vec!["io.network.http"])
        );
        assert_eq!(
            narrowed("file_get_contents", Some(Literal("php://filter/resource=/etc/hosts")), None),
            Some(vec!["io.files.read"])
        );
        // One step, no more: a filter naming another filter stops at `None`.
        assert_eq!(
            narrowed("file_get_contents", Some(Literal("php://filter/resource=php://filter/resource=/etc/hosts")), None),
            None
        );
        assert_eq!(narrowed("file_get_contents", Some(Literal("php://filter/read=x")), None), None);
    }

    #[test]
    fn an_unknown_scheme_keeps_the_io_default() {
        // A userland `stream_wrapper_register('acme', …)`: ruling D-W1.
        assert_eq!(narrowed("file_get_contents", Some(Literal("acme://bucket/key")), None), None);
        assert_eq!(narrowed("file_get_contents", Some(Literal("foo://x")), None), None);
        assert_eq!(narrowed("file_get_contents", None, None), None);
        assert_eq!(narrowed("strlen", Some(Literal("/tmp/x")), None), None);
        assert_eq!(narrowed("error_log", Some(Literal("/tmp/x")), None), None);
        assert_eq!(narrowed("session_start", Some(Literal("/tmp/x")), None), None);
    }

    #[test]
    fn fopen_composes_its_direction_from_a_literal_mode() {
        assert_eq!(narrowed("fopen", Some(Literal("/tmp/x")), Some(Literal("r"))), Some(vec!["io.files.read"]));
        assert_eq!(narrowed("fopen", Some(Literal("/tmp/x")), Some(Literal("rb"))), Some(vec!["io.files.read"]));
        assert_eq!(narrowed("fopen", Some(Literal("/tmp/x")), Some(Literal("w"))), Some(vec!["io.files.write"]));
        assert_eq!(narrowed("fopen", Some(Literal("/tmp/x")), Some(Literal("a"))), Some(vec!["io.files.write"]));
        assert_eq!(narrowed("fopen", Some(Literal("/tmp/x")), Some(Literal("xb"))), Some(vec!["io.files.write"]));
        // A `+` opens both directions: the parent.
        assert_eq!(narrowed("fopen", Some(Literal("/tmp/x")), Some(Literal("r+"))), Some(vec!["io.files"]));
        assert_eq!(narrowed("fopen", Some(Literal("/tmp/x")), Some(Literal("w+b"))), Some(vec!["io.files"]));
        assert_eq!(narrowed("fopen", Some(Literal("/tmp/x")), None), Some(vec!["io.files"]));
        assert_eq!(narrowed("fopen", Some(Literal("/tmp/x")), Some(Constant("SOME_MODE"))), Some(vec!["io.files"]));
        assert_eq!(narrowed("fopen", Some(Literal("https://h/r")), None), Some(vec!["io.network.http"]));
    }

    #[test]
    fn the_resource_rows_narrow_only_on_the_predefined_constants() {
        assert_eq!(narrowed("fwrite", Some(Constant("STDOUT")), None), Some(vec!["io.output.stdout"]));
        assert_eq!(narrowed("fputs", Some(Constant("STDERR")), None), Some(vec!["io.output.stderr"]));
        assert_eq!(narrowed("fread", Some(Constant("STDIN")), None), Some(vec!["io.input"]));
        assert_eq!(narrowed("fgets", Some(Constant("STDIN")), None), Some(vec!["io.input"]));
        assert_eq!(narrowed("fpassthru", Some(Constant("STDIN")), None), Some(vec!["io.input", "io.output.buffer"]));
        assert_eq!(narrowed("fwrite", Some(Constant("SOCKET")), None), None);
        // Constants are case-sensitive in PHP, so `stdout` is a different name.
        assert_eq!(narrowed("fwrite", Some(Constant("stdout")), None), None);
        assert_eq!(narrowed("fwrite", Some(Literal("/tmp/x")), None), None);
        assert_eq!(narrowed("file_get_contents", Some(Constant("STDIN")), None), None);
    }

    #[test]
    fn the_two_target_rows_read_each_side_in_its_own_role() {
        assert_eq!(
            narrowed("copy", Some(Literal("/a")), Some(Literal("/b"))),
            Some(vec!["io.files.read", "io.files.write"])
        );
        assert_eq!(narrowed("rename", Some(Literal("/a")), Some(Literal("/b"))), Some(vec!["io.files.write"]));
        assert_eq!(
            narrowed("copy", Some(Literal("https://h/a")), Some(Literal("/b"))),
            Some(vec!["io.network.http", "io.files.write"])
        );
        assert_eq!(
            narrowed("copy", Some(Literal("/a")), Some(Literal("ssh2.sftp://h/b"))),
            Some(vec!["io.files.read", "io.network"])
        );
        assert_eq!(
            narrowed("rename", Some(Literal("ftp://h/a")), Some(Literal("/b"))),
            Some(vec!["io.network", "io.files.write"])
        );
        // One side unprovable: `io` default, whose union with anything is `io`.
        assert_eq!(narrowed("copy", Some(Literal("/a")), None), None);
        assert_eq!(narrowed("copy", None, Some(Literal("/b"))), None);
        assert_eq!(narrowed("copy", Some(Literal("acme://a")), Some(Literal("/b"))), None);
        assert_eq!(narrowed("copy", Some(Literal("/a")), Some(Literal("acme://b"))), None);
    }

    #[test]
    fn the_stat_and_unlink_family_narrows_by_scheme_but_not_by_pseudo_stream() {
        for name in ["unlink", "mkdir", "rmdir", "touch"] {
            assert_eq!(narrowed(name, Some(Literal("/tmp/x")), None), Some(vec!["io.files.write"]), "{name}");
        }
        for name in ["scandir", "file_exists", "is_file", "is_dir"] {
            assert_eq!(narrowed(name, Some(Literal("/tmp/x")), None), Some(vec!["io.files.read"]), "{name}");
        }
        assert_eq!(narrowed("unlink", Some(Literal("ssh2.sftp://h/x")), None), Some(vec!["io.network"]));
        assert_eq!(narrowed("mkdir", Some(Literal("ftp://h/d")), None), Some(vec!["io.network"]));
        assert_eq!(narrowed("file_exists", Some(Literal("ssh2.sftp://h/x")), None), Some(vec!["io.network"]));
        assert_eq!(narrowed("is_dir", Some(Literal("ftp://h/d")), None), Some(vec!["io.network"]));
        // A `php://` target is not a question these functions ask.
        assert_eq!(narrowed("unlink", Some(Literal("php://stdout")), None), None);
        assert_eq!(narrowed("is_file", Some(Literal("php://input")), None), None);
        assert_eq!(narrowed("file_exists", Some(Literal("php://filter/resource=/x")), None), None);
        assert_eq!(narrowed("mkdir", Some(Literal("/tmp/d")), Some(Literal("0777"))), Some(vec!["io.files.write"]));
        assert_eq!(narrowed("scandir", Some(Literal("/tmp")), Some(Literal("1"))), Some(vec!["io.files.read"]));
        assert_eq!(narrowed("unlink", Some(Constant("STDOUT")), None), None);
    }

    // ---- issue #851: purity certified without folding ------------------------

    /// The type questions answer the empty row and stay off the fold
    /// allowlist: narrowing already answers a predicate, so executing one in
    /// the sidecar would add nothing.
    #[test]
    fn the_type_questions_are_certified_pure_without_folding() {
        for name in [
            "is_string", "is_int", "is_integer", "is_long", "is_float", "is_double", "is_bool",
            "is_array", "is_null", "is_object", "is_scalar", "is_numeric", "is_iterable",
            "is_countable", "is_resource", "get_debug_type", "IS_INT", "get_DEBUG_TYPE",
        ] {
            assert_eq!(effect_labels(name), Some(&[][..]), "{name} is certified pure");
            assert!(!foldable(name), "{name} must NOT become foldable");
        }
        // `gettype` was pure already, through the allowlist.
        assert!(foldable("gettype") && effect_labels("gettype") == Some(&[][..]));
    }

    /// The array readers answer the empty row and stay off the fold allowlist:
    /// shape projection already answers each of them.
    #[test]
    fn the_array_readers_are_certified_pure_without_folding() {
        for name in [
            "array_first", "array_last", "array_key_first", "array_key_last", "array_values",
            "array_flip", "array_reverse", "array_slice", "array_key_exists", "key_exists",
            "array_is_list", "ARRAY_VALUES",
        ] {
            assert_eq!(effect_labels(name), Some(&[][..]), "{name} is certified pure");
            assert!(!foldable(name), "{name} must NOT become foldable");
        }
    }

    /// An alias is one C handler under a second spelling, so its row cannot
    /// differ from its target's.
    #[test]
    fn a_certified_alias_answers_as_its_target() {
        for (alias, target) in [
            ("is_integer", "is_int"),
            ("is_long", "is_int"),
            ("is_double", "is_float"),
            ("key_exists", "array_key_exists"),
        ] {
            assert_eq!(effect_labels(alias), effect_labels(target), "{alias} is {target}");
        }
    }

    /// `array_keys` is pure with one argument and uncatalogued in every other
    /// form: given a `$filter_value` it compares loosely with every element,
    /// and comparing an object with a string runs its `__toString`.
    #[test]
    fn array_keys_is_pure_only_at_one_argument() {
        assert_eq!(effect_labels("array_keys"), None, "the argument-blind row is the search form's");
        assert!(super::pure_at_arity("array_keys", 1));
        assert!(super::pure_at_arity("array_KEYS", 1));
        for n in [0, 2, 3] {
            assert!(!super::pure_at_arity("array_keys", n), "array_keys with {n} arguments");
        }
        // No other name is certified this way, whatever its row says.
        for name in ["array_values", "is_int", "array_search", "in_array", "strlen"] {
            assert!(!super::pure_at_arity(name, 1), "{name} has no arity row");
        }
    }

    /// The parts of the certification rule the catalog's own tables can state,
    /// held for every certified name and for `array_keys`: no reference, no
    /// callback in any shape, no throw row for the throws pass to have missed,
    /// and every parameter typed so that an object either cannot reach it or
    /// reaches a `mixed` slot the evidence covers. A `string` parameter is the
    /// one refused by type: coercive mode converts an object argument through
    /// its `__toString`.
    #[test]
    fn every_certified_name_meets_the_rule_the_tables_can_check() {
        const PARAM_TYPES: &[&str] = &["mixed", "array", "int", "?int", "bool"];
        for &name in super::CERTIFIED_PURE.iter().chain(&["array_keys"]) {
            assert!(!foldable(name), "{name} is on the allowlist, which answers it already");
            let facts = param_facts(name).unwrap_or_else(|| panic!("{name} was not mined"));
            assert!(facts.by_ref.is_empty(), "{name} takes a reference");
            assert!(facts.callable.is_empty(), "{name} takes a callable");
            assert!(super::callback_carriers(name).is_empty(), "{name} carries a callback");
            assert!(out_params(name).is_none(), "{name} has an out-parameter row");
            // `array_keys` carries the `Error` of its search form, which compares
            // two recursive arrays; at the one argument it is certified at, the
            // throw lane reads it as raising nothing (`function_throws`).
            assert!(
                name == "array_keys" || crate::builtin_throws(name).is_none(),
                "{name} has a throw row"
            );
            for ty in facts.params {
                assert!(PARAM_TYPES.contains(ty), "{name} declares `{ty}`");
            }
        }
    }

    /// The exclusions, asserted by name so the boundary is not implied by
    /// absence. Each can run userland, read engine state, or throw what no row
    /// records, and PHPStan's metadata calls `current`, `key` and `get_class`
    /// side-effect-free all the same.
    #[test]
    fn the_names_that_can_run_userland_stay_uncatalogued() {
        for name in [
            // A lazy object's initializer runs when its property table is read.
            "current", "key",
            // `Error` with no argument outside a class.
            "get_class",
            // Autoload a class named by a string.
            "is_callable", "is_a", "is_subclass_of", "get_parent_class", "class_exists",
            "interface_exists",
            // Read engine symbol tables that a later declaration changes.
            "defined", "function_exists",
            // Compare or cast a value, reaching `__toString`.
            "array_search", "array_combine",
            // `string` parameters, converted through `__toString`.
            "strcmp", "ord", "dirname",
            // Object identity is `nondeterministic` (ADR-0008).
            "spl_object_id", "spl_object_hash",
        ] {
            assert_eq!(effect_labels(name), None, "{name} must stay uncatalogued");
        }
    }
}
