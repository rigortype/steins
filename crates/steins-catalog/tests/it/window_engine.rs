//! What the three window oracles share (issue #1162): the engine on the PATH, the
//! committed tables they hold to it, and the rule for a missing engine.
//!
//! The catalog is mined at the newest tag of the PHP version window
//! (`steins_catalog::WINDOW_FLOOR_PHP` to `PINNED_PHP`) and claimed for every minor in
//! it. CI runs the test job on each window minor, so these oracles are that claim held
//! by the engines themselves. Off CI a missing `php` is a loud skip; under `CI` it fails,
//! as the locale oracles do, because a green run that asked no engine means nothing.
//!
//! Two more ways a green run could mean nothing are closed here. CI names the matrix
//! minor in `STEINS_WINDOW_MINOR` and the engine has to be that minor, so a drifted
//! setup-php does not hold the catalog to the wrong PHP. And each oracle prints what it
//! checked to the job log ([`report`]) and asserts a floor ([`floor`]), so a runner
//! with few extensions cannot pass by checking few rows.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::process::{Command, Stdio};

/// The engine the oracles ask: its minor and its loaded extensions, lowercased.
pub(super) struct Engine {
    pub(super) minor: (u16, u16),
    pub(super) version: String,
    pub(super) extensions: Vec<String>,
    /// The engine's internal functions, lowercased.
    pub(super) functions: Vec<String>,
}

impl Engine {
    /// The live `php` on the PATH, or `None` (a skip off CI, a failure on CI).
    pub(super) fn on_path() -> Option<Self> {
        let Ok(out) = Command::new("php")
            .args([
                "-r",
                r#"echo PHP_VERSION, "\n", implode(",", get_loaded_extensions()), "\n",
                     implode(",", get_defined_functions()['internal']), "\n";"#,
            ])
            .output()
        else {
            unavailable("php is not on PATH");
            return None;
        };
        assert!(out.status.success(), "php -r failed: {}", String::from_utf8_lossy(&out.stderr));
        let text = String::from_utf8(out.stdout).expect("utf8");
        let mut lines = text.lines();
        let version = lines.next().expect("PHP_VERSION").to_owned();
        let mut parts = version.split('.').map(|p| p.parse::<u16>().unwrap_or(0));
        let minor = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
        expect_matrix_minor(minor, &version);
        let mut list = || -> Vec<String> {
            lines.next().unwrap_or("").split(',').map(str::to_ascii_lowercase).collect()
        };
        let extensions = list();
        let mut functions = list();
        functions.sort();
        Some(Self { minor, version, extensions, functions })
    }

    /// Whether the extension a stub path belongs to is loaded here.
    pub(super) fn loads(&self, stub: &str) -> bool {
        self.extensions.contains(&extension_of(stub))
    }

    /// Whether this engine declares the builtin function `name`.
    pub(super) fn declares(&self, name: &str) -> bool {
        self.functions.binary_search(&name.to_ascii_lowercase()).is_ok()
    }

    /// Whether this engine is a minor of the verified window. An engine outside it is
    /// no evidence about the window, and these tests do not claim to hold there.
    pub(super) fn in_window(&self) -> bool {
        steins_catalog::in_verified_window(self.minor, Some(self.minor))
    }
}

/// The engine has to be the minor the CI matrix asked for (`STEINS_WINDOW_MINOR`, set by
/// `.github/workflows/ci.yml`'s test step). Under `CI` the variable is required; off CI
/// it is checked when set and otherwise noted.
fn expect_matrix_minor(minor: (u16, u16), version: &str) {
    match std::env::var("STEINS_WINDOW_MINOR") {
        Ok(asked) => assert_eq!(
            asked,
            format!("{}.{}", minor.0, minor.1),
            "STEINS_WINDOW_MINOR asks for PHP {asked}, and the `php` on PATH is {version}"
        ),
        Err(_) => {
            assert!(
                std::env::var_os("CI").is_none(),
                "under CI the window oracles need STEINS_WINDOW_MINOR, the matrix minor the engine must be"
            );
            report(&format!("NOTE: STEINS_WINDOW_MINOR is unset; the engine on PATH is PHP {version}"));
        }
    }
}

/// One line to the job log, past the test harness's capture: a passing oracle's counts
/// are the evidence of what it checked, and `eprintln!` would swallow them.
pub(super) fn report(line: &str) {
    let _ = writeln!(std::io::stderr().lock(), "{line}");
}

/// Assert that an oracle checked at least `floors`' entry for this engine's minor (the
/// lowest entry for a minor the table does not name). The floors are what any build of
/// that minor checks, so falling under one is a runner that asked too little.
pub(super) fn floor(engine: &Engine, what: &str, checked: usize, floors: &[((u16, u16), usize)]) {
    let min = floors
        .iter()
        .find(|(m, _)| *m == engine.minor)
        .or_else(|| floors.iter().min_by_key(|(_, n)| *n))
        .map_or(0, |(_, n)| *n);
    assert!(
        checked >= min,
        "PHP {} checked only {checked} {what}, under the floor of {min}: does this runner lack extensions?",
        engine.version
    );
}

/// Whether the oracle cannot run: a loud skip off CI, a failure on CI.
pub(super) fn unavailable(reason: &str) {
    assert!(
        std::env::var_os("CI").is_none(),
        "the window oracle cannot run on CI: {reason}; the test job installs php for every window minor"
    );
    report(&format!("SKIP: {reason}; window oracle not run"));
}

/// Run `php -d display_errors=stderr -r <script>` with `stdin`, and return its stdout.
pub(super) fn php(script: &str, stdin: &str) -> String {
    let mut child = Command::new("php")
        .args(["-d", "display_errors=stderr", "-r", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn php");
    child.stdin.take().expect("stdin").write_all(stdin.as_bytes()).expect("write");
    let out = child.wait_with_output().expect("php run");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The extension a stub's path (`ext/dom/php_dom.stub.php:8`) belongs to, as
/// `get_loaded_extensions` names it, lowercased.
pub(super) fn extension_of(stub: &str) -> String {
    let mut parts = stub.split('/');
    match (parts.next(), parts.next()) {
        (Some("ext"), Some("opcache")) => "zend opcache".to_owned(),
        (Some("ext"), Some(dir)) => dir.to_owned(),
        _ => "core".to_owned(),
    }
}

/// The `[[table]]` rows of a committed TOML under `docs/research/phpsrc-mining/`, each
/// as its `key = value` lines with the value decoded when it is a string. The files are
/// generated or curated in one fixed shape, one key per line, so a line scan reads them;
/// a value that is no string (`false`, `0`, `[...]`) is kept as written.
pub(super) fn rows(file: &str, table: &str) -> Vec<BTreeMap<String, String>> {
    let path = format!("{}/../../docs/research/phpsrc-mining/{file}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    let header = format!("[[{table}]]");
    let mut rows: Vec<BTreeMap<String, String>> = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        if line.starts_with('[') {
            inside = line == header;
            if inside {
                rows.push(BTreeMap::new());
            }
            continue;
        }
        let Some((key, value)) = line.split_once(" = ") else { continue };
        if inside && !key.starts_with('#') {
            rows.last_mut().expect("a row").insert(key.to_owned(), decode(value));
        }
    }
    rows
}

/// A TOML basic (`"…"`) or literal (`'…'`) string's text; anything else as written.
fn decode(value: &str) -> String {
    if let Some(inner) = value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')) {
        return inner.to_owned();
    }
    let Some(inner) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) else {
        return value.to_owned();
    };
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => panic!("a dangling escape in {value}"),
        }
    }
    out
}
