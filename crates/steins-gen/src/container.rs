//! The payload-agnostic artifact container: one file per package, a section a
//! named byte range. Layout, all integers little-endian:
//!
//! ```text
//! magic      8 bytes   b"steinsgn"
//! schema     u32       exact match against SCHEMA_VERSION, or miss
//! count      u32       number of directory entries
//! directory  count × { name 16 bytes (NUL-padded), offset u64, len u64 }
//! sections   contiguous payload bytes, in directory order
//! ```
//!
//! A reader seeks to one section without decoding any other; what the bytes
//! *mean* is the payload owner's business and explicitly a cache format — no
//! migration, no cross-version reads. Decoding is bounded: the per-file
//! ceiling ([`DecodeBudget`]) is checked before any allocation, and every
//! violation or parse failure is a [`Miss`], never a panic.

use std::fmt;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::names::{PackageName, SectionName};

/// The artifact schema version. It participates in the generation
/// fingerprint, so bumping it obsoletes every stored generation at once. A
/// mismatch is a miss; there is no migration path by design (ADR-0092 §2).
/// Bumping it is the whole migration — an artifact of the previous schema
/// becomes an ordinary [`Miss`] and one rebuild.
///
/// Bump it when a format changes that is read **before the analyzer gate, or
/// across analyzer versions**. The gate is `load_trees` in `steins-infer`,
/// which refuses a package whose `sources` record names another analyzer
/// version before any of that package's trace or facts payload is decoded.
/// So a bump covers:
///
/// - this crate's framing: the container header and directory, the manifest,
///   `CURRENT`, and how artifacts and the sidecar are named;
/// - the `sources` record, the gate's own input;
/// - the `symbols` shard layout, the `summaries` layout and the JSON of the
///   per-file payload directories, each decoded before the gate or before its
///   own licence check: a bump keeps every such decoder meeting an old file as
///   a miss, not a misdecode;
/// - the fold table: its identity, its row format, the `request_key` spelling
///   and the `parse_*_result` readers. It is the one cross-version read whose
///   content reaches findings, and neither the analyzer gate nor the runner
///   hash covers it. A new axis in its identity, as `strict_keyed` was, is the
///   other way to refuse old rows.
///
/// The trace, facts and contracts payloads need no bump. They are decoded, if
/// at all, only past the gate, and a change to what writes or reads them moves
/// the analyzer fingerprint, which refuses every stored one first; this rule
/// is exactly as sound as that fingerprint.
///
/// The history knows four kinds, and one bump is often several:
///
/// - **layout**: a codec, or where a section's bytes live, changed — any
///   format above;
/// - **misdecode**: the wire codec carries an enum variant by index and a
///   struct's fields by position, so a variant inserted ahead of another, or a
///   field added, makes old bytes decode as something never written — the
///   wire-coded formats above, the `symbols` shard and the `summaries` rows;
/// - **under-answer**: old bytes decode, but say less than this binary would,
///   so a replay answers `unknown` or wider where this binary decides;
/// - **meaning**: old bytes decode, but say something this binary no longer
///   means, so a replay answers something wrong.
///
/// The last two now arise only in the fold table: the shard and the
/// directories reach no finding across analyzer versions, and a `summaries`
/// row replays only under a stamp that names the analyzer. Within what the
/// number covers, no bump is optional: ADR-0092 §2 forbids a miss that changes
/// meaning, and the bump is what makes an old artifact miss rather than serve
/// an answer a cold run would not give. The history — one row per bump, with
/// its issue, its kind and the reasoning it landed with, and the note that
/// narrowed this rule (#828) — is `docs/internal-spec/generation-schema.md`.
pub const SCHEMA_VERSION: u32 = 25;

const MAGIC: [u8; 8] = *b"steinsgn";
const HEADER_LEN: u64 = 16;
const DIR_ENTRY_LEN: u64 = 32;
const NAME_FIELD_LEN: usize = 16;
const WRITE_BUFFER: usize = 64 << 10;

/// Why a read degraded to rebuild-from-source. Every variant means the same
/// thing to the caller — rebuild; the standing invariant is that a miss may
/// change cost, never meaning (ADR-0092 §2). The reasons exist so `doctor`
/// can one day say *why* the cache did not serve.
#[derive(Debug)]
pub enum Miss {
    Io(io::Error),
    BadMagic,
    SchemaMismatch { found: u32 },
    Truncated,
    Corrupt(&'static str),
    OverBudget { need: u64, ceiling: u64 },
    AbsentSection(SectionName),
    AbsentPackage(PackageName),
    AbsentGeneration,
}

impl fmt::Display for Miss {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Miss::Io(e) => write!(f, "io: {e}"),
            Miss::BadMagic => f.write_str("not a steins-gen artifact (bad magic)"),
            Miss::SchemaMismatch { found } => {
                write!(f, "schema {found}, this build reads only {SCHEMA_VERSION}")
            }
            Miss::Truncated => f.write_str("truncated"),
            Miss::Corrupt(what) => write!(f, "corrupt: {what}"),
            Miss::OverBudget { need, ceiling } => {
                write!(f, "{need} bytes exceeds the decode ceiling of {ceiling}")
            }
            Miss::AbsentSection(name) => write!(f, "no section named {name}"),
            Miss::AbsentPackage(name) => write!(f, "no package named {name}"),
            Miss::AbsentGeneration => f.write_str("the named generation is not in the store"),
        }
    }
}

impl std::error::Error for Miss {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Miss::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for Miss {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::UnexpectedEof => Miss::Truncated,
            _ => Miss::Io(e),
        }
    }
}

/// The per-file allocation ceiling, checked against a file's stat length
/// before anything is read and hence before anything is allocated. A file
/// over the ceiling is a miss, not an attempt.
#[derive(Debug, Clone, Copy)]
pub struct DecodeBudget {
    pub max_file_bytes: u64,
}

impl Default for DecodeBudget {
    /// 1 GiB — far above any artifact the builder writes today, low enough
    /// that a corrupt length field cannot ask for the address space.
    fn default() -> Self { Self { max_file_bytes: 1 << 30 } }
}

/// A section was added twice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateSection(pub SectionName);

impl fmt::Display for DuplicateSection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "section {} added twice", self.0)
    }
}

impl std::error::Error for DuplicateSection {}

/// Accumulates sections in memory and writes the complete container in one
/// pass — the file exists on disk only in its finished form, fsynced, so a
/// torn write can never masquerade as a short artifact. (Torn *candidates*
/// are the store's problem; see the in-progress marker.) [`ArtifactWriter`]
/// writes the same bytes without holding the sections.
///
/// Not every artifact in a generation goes through here: one that another
/// generation already holds byte for byte is shared rather than rebuilt
/// (`Candidate::adopt_artifact`), which writes no bytes and needs no barrier.
#[derive(Default)]
pub struct ArtifactBuilder {
    sections: Vec<(SectionName, Vec<u8>)>,
}

impl ArtifactBuilder {
    pub fn new() -> Self { Self::default() }

    /// Add one section. Order is preserved on disk; names must be unique.
    pub fn section(&mut self, name: SectionName, bytes: Vec<u8>) -> Result<(), DuplicateSection> {
        if self.sections.iter().any(|(n, _)| *n == name) {
            return Err(DuplicateSection(name));
        }
        self.sections.push((name, bytes));
        Ok(())
    }

    /// Write the container to `path` and fsync it. The store calls this for
    /// you via `Candidate::write_artifact`; it is public so tests and tools
    /// can build containers anywhere.
    ///
    /// `path` must not exist: the open is `O_CREAT | O_EXCL`, so a write can
    /// never truncate a name that is already there. That is what makes an
    /// artifact *shared* with another generation (`crate::share`) safe to
    /// alias — the only writer in this crate cannot reach an existing inode,
    /// hard link or not — and it turns a double write into a loud
    /// `AlreadyExists` rather than a silent overwrite.
    ///
    /// The fsync is the one durability barrier the store keeps, and it is here
    /// rather than in the publish chain for a reason: section bytes are the
    /// only thing in a generation whose loss could be *undetectable*. Every
    /// other file the store writes is strictly parsed and self-identifying, so
    /// a torn one is a [`Miss`] and a rebuild; a torn payload could in
    /// principle decode. See `crate::store` for the full argument.
    pub fn write_to(&self, path: &Path) -> io::Result<()> {
        let mut file = File::create_new(path)?;
        let mut out = io::BufWriter::new(&mut file);
        out.write_all(&MAGIC)?;
        out.write_all(&SCHEMA_VERSION.to_le_bytes())?;
        out.write_all(&(self.sections.len() as u32).to_le_bytes())?;
        let mut offset = HEADER_LEN + DIR_ENTRY_LEN * self.sections.len() as u64;
        for (name, bytes) in &self.sections {
            out.write_all(&name_field(name))?;
            out.write_all(&offset.to_le_bytes())?;
            out.write_all(&(bytes.len() as u64).to_le_bytes())?;
            offset += bytes.len() as u64;
        }
        for (_, bytes) in &self.sections {
            out.write_all(bytes)?;
        }
        out.flush()?;
        drop(out);
        file.sync_all()
    }
}

/// Writes the same container [`ArtifactBuilder`] does, one section at a time,
/// without holding a section's bytes: the layout puts the directory — each
/// section's offset and length — *before* the sections, so the writer
/// declares the section names up front, reserves the directory, streams each
/// section through a sink that counts what passes, and seeks back to fill the
/// directory in once every length is known. The file's bytes are those
/// `ArtifactBuilder::write_to` writes for the same sections, so a store built
/// either way is the same store and the layout needs no new schema version.
///
/// Sections are written in the declared order, each exactly once, and
/// [`Self::finish`] refuses a file with one missing. The file is created
/// `O_CREAT | O_EXCL` like the builder's, and fsynced by `finish`. A file the
/// writer has not finished is one a reader would call a miss (its directory
/// is still zeros), and it is only ever inside a candidate, which is not
/// reachable until the whole of it is published: a writer dropped before
/// `finish` leaves its partial file for the candidate's removal.
pub struct ArtifactWriter {
    out: io::BufWriter<File>,
    path: std::path::PathBuf,
    names: Vec<SectionName>,
    lens: Vec<u64>,
    spills: u32,
}

impl ArtifactWriter {
    /// Create the file at `path` (which must not exist) and reserve the
    /// directory for `names`, which must be distinct.
    pub fn create(path: &Path, names: &[SectionName]) -> io::Result<Self> {
        for (i, name) in names.iter().enumerate() {
            if names[..i].contains(name) {
                let dup = DuplicateSection(name.clone());
                return Err(io::Error::new(io::ErrorKind::InvalidInput, dup));
            }
        }
        let count = u32::try_from(names.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "too many sections"))?;
        let mut out = io::BufWriter::with_capacity(WRITE_BUFFER, File::create_new(path)?);
        out.write_all(&MAGIC)?;
        out.write_all(&SCHEMA_VERSION.to_le_bytes())?;
        out.write_all(&count.to_le_bytes())?;
        out.write_all(&vec![0u8; DIR_ENTRY_LEN as usize * names.len()])?;
        Ok(Self {
            out,
            path: path.to_owned(),
            names: names.to_vec(),
            lens: Vec::with_capacity(names.len()),
            spills: 0,
        })
    }

    /// Write the next declared section: whatever `fill` writes to the sink is
    /// the section's bytes, and its length is what the directory will say.
    pub fn write_section(
        &mut self,
        fill: impl FnOnce(&mut dyn Write) -> io::Result<()>,
    ) -> io::Result<()> {
        if self.lens.len() == self.names.len() {
            return Err(io::Error::other("every declared section is already written"));
        }
        let mut sink = Counting { inner: &mut self.out, written: 0 };
        fill(&mut sink)?;
        self.lens.push(sink.written);
        Ok(())
    }

    /// A scratch file beside the artifact for a section whose own head depends
    /// on what follows it — a per-file payload directory, which lists every
    /// payload's length before the first payload. The caller streams the
    /// payloads into it and later copies them out behind the head
    /// ([`Spill::copy_to`]); it removes itself when dropped.
    pub fn spill(&mut self) -> io::Result<Spill> {
        self.spills += 1;
        let mut name = self.path.as_os_str().to_owned();
        name.push(format!(".spill-{}", self.spills));
        Spill::create(name.into())
    }

    /// Fill the directory in, flush and fsync. Every declared section must
    /// have been written.
    pub fn finish(mut self) -> io::Result<()> {
        if self.lens.len() != self.names.len() {
            return Err(io::Error::other("a declared section was never written"));
        }
        let mut directory = Vec::with_capacity(DIR_ENTRY_LEN as usize * self.names.len());
        let mut offset = HEADER_LEN + DIR_ENTRY_LEN * self.names.len() as u64;
        for (name, &len) in self.names.iter().zip(&self.lens) {
            directory.extend_from_slice(&name_field(name));
            directory.extend_from_slice(&offset.to_le_bytes());
            directory.extend_from_slice(&len.to_le_bytes());
            offset += len;
        }
        self.out.seek(SeekFrom::Start(HEADER_LEN))?;
        self.out.write_all(&directory)?;
        self.out.flush()?;
        self.out.get_ref().sync_all()
    }
}

/// Counts the bytes that pass through to the artifact.
struct Counting<'a> {
    inner: &'a mut io::BufWriter<File>,
    written: u64,
}

impl Write for Counting<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.written += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> { self.inner.flush() }
}

/// A scratch file named for its artifact (`<artifact>.spill-N`, in the same
/// directory): written once, read back once, and removed when dropped,
/// whichever way the build ends.
pub struct Spill {
    path: std::path::PathBuf,
    file: Option<io::BufWriter<File>>,
    written: u64,
}

impl Spill {
    fn create(path: std::path::PathBuf) -> io::Result<Self> {
        let file = io::BufWriter::with_capacity(WRITE_BUFFER, File::create_new(&path)?);
        Ok(Self { path, file: Some(file), written: 0 })
    }

    /// How many bytes have been written so far.
    #[must_use]
    pub fn len(&self) -> u64 { self.written }

    #[must_use]
    pub fn is_empty(&self) -> bool { self.written == 0 }

    /// Copy everything written to `out`, in order, and drop the file.
    pub fn copy_to(mut self, out: &mut dyn Write) -> io::Result<()> {
        let buffered = self.file.take().expect("a spill is read once");
        let mut file = buffered.into_inner().map_err(io::IntoInnerError::into_error)?;
        file.seek(SeekFrom::Start(0))?;
        let mut buf = vec![0u8; WRITE_BUFFER];
        let mut remaining = self.written;
        while remaining > 0 {
            let want = buf.len().min(remaining as usize);
            file.read_exact(&mut buf[..want])?;
            out.write_all(&buf[..want])?;
            remaining -= want as u64;
        }
        Ok(())
    }
}

impl Write for Spill {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.file.as_mut().expect("a spill is written before it is read").write(buf)?;
        self.written += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.as_mut().expect("a spill is written before it is read").flush()
    }
}

impl Drop for Spill {
    fn drop(&mut self) {
        // Close before removing: an open file cannot be removed everywhere.
        self.file = None;
        let _ = std::fs::remove_file(&self.path);
    }
}

struct DirEntry {
    name: SectionName,
    offset: u64,
    len: u64,
}

/// Reads one artifact: validates the header and directory up front (strictly —
/// sections must tile the file exactly as the writer laid them), then serves
/// individual sections by seek + exact read.
pub struct ArtifactReader {
    file: File,
    directory: Vec<DirEntry>,
}

impl ArtifactReader {
    /// Open and validate. Everything that can be wrong — absent file, foreign
    /// magic, schema drift, truncation, a directory that lies about its
    /// offsets, a file over `budget` — comes back as a [`Miss`].
    pub fn open(path: &Path, budget: DecodeBudget) -> Result<Self, Miss> {
        let mut file = File::open(path)?;
        let file_len = file.metadata()?.len();
        if file_len > budget.max_file_bytes {
            return Err(Miss::OverBudget { need: file_len, ceiling: budget.max_file_bytes });
        }
        let mut header = [0u8; HEADER_LEN as usize];
        file.read_exact(&mut header)?;
        if header[0..8] != MAGIC {
            return Err(Miss::BadMagic);
        }
        let schema = u32::from_le_bytes(header[8..12].try_into().unwrap());
        if schema != SCHEMA_VERSION {
            return Err(Miss::SchemaMismatch { found: schema });
        }
        let count = u32::from_le_bytes(header[12..16].try_into().unwrap()) as u64;
        // The directory allocation is bounded by this check: count entries
        // must fit in what the stat length promised.
        if HEADER_LEN + count * DIR_ENTRY_LEN > file_len {
            return Err(Miss::Truncated);
        }
        let mut directory = Vec::with_capacity(count as usize);
        let mut expected_offset = HEADER_LEN + count * DIR_ENTRY_LEN;
        let mut raw = [0u8; DIR_ENTRY_LEN as usize];
        for _ in 0..count {
            file.read_exact(&mut raw)?;
            let name = parse_name_field(&raw[..NAME_FIELD_LEN])?;
            let offset = u64::from_le_bytes(raw[16..24].try_into().unwrap());
            let len = u64::from_le_bytes(raw[24..32].try_into().unwrap());
            if offset != expected_offset {
                return Err(Miss::Corrupt("directory offsets do not tile the file"));
            }
            expected_offset =
                offset.checked_add(len).ok_or(Miss::Corrupt("section length overflows"))?;
            if directory.iter().any(|e: &DirEntry| e.name == name) {
                return Err(Miss::Corrupt("duplicate section name"));
            }
            directory.push(DirEntry { name, offset, len });
        }
        if expected_offset != file_len {
            return Err(Miss::Truncated);
        }
        Ok(Self { file, directory })
    }

    /// The section names, in on-disk order.
    pub fn sections(&self) -> impl Iterator<Item = &SectionName> {
        self.directory.iter().map(|e| &e.name)
    }

    pub fn has_section(&self, name: &SectionName) -> bool {
        self.directory.iter().any(|e| e.name == *name)
    }

    /// A section's byte length, without reading it.
    pub fn section_len(&self, name: &SectionName) -> Option<u64> {
        self.directory.iter().find(|e| e.name == *name).map(|e| e.len)
    }

    /// Read one section's bytes: one seek, one exact read, nothing else
    /// touched. The bytes are the payload owner's to decode — and the owner's
    /// parse failures are misses too, by the same invariant.
    pub fn section(&mut self, name: &SectionName) -> Result<Vec<u8>, Miss> {
        let entry = self
            .directory
            .iter()
            .find(|e| e.name == *name)
            .ok_or_else(|| Miss::AbsentSection(name.clone()))?;
        let (offset, len) = (entry.offset, entry.len);
        self.read_range(offset, len)
    }

    /// Read `len` bytes at `offset` *within* the named section (offset 0 is
    /// the section's first byte). The sub-range primitive a payload's own
    /// nested index stands on (issue #487): the trace payload keeps a
    /// per-file directory inside one section, and a reader after one file
    /// must not pay for the rest. Still payload-agnostic — what this crate
    /// serves is a bounded window into a named range, nothing about what the
    /// window means. A range outside the section's extent is a [`Miss`].
    pub fn section_slice(
        &mut self,
        name: &SectionName,
        offset: u64,
        len: u64,
    ) -> Result<Vec<u8>, Miss> {
        let entry = self
            .directory
            .iter()
            .find(|e| e.name == *name)
            .ok_or_else(|| Miss::AbsentSection(name.clone()))?;
        let end = offset.checked_add(len).ok_or(Miss::Corrupt("sub-range overflows"))?;
        if end > entry.len {
            return Err(Miss::Corrupt("sub-range outside its section"));
        }
        let start = entry.offset + offset;
        self.read_range(start, len)
    }

    /// One seek, one exact read of `len` bytes at the absolute `offset`.
    /// Callers have already bounds-checked the range against the directory,
    /// which `open` validated against the file's stat length (and hence the
    /// decode budget), so the allocation here is budget-bounded.
    fn read_range(&mut self, offset: u64, len: u64) -> Result<Vec<u8>, Miss> {
        let len = usize::try_from(len).map_err(|_| Miss::Corrupt("section length overflows"))?;
        let mut bytes = vec![0u8; len];
        self.file.seek(SeekFrom::Start(offset))?;
        self.file.read_exact(&mut bytes)?;
        Ok(bytes)
    }
}

fn name_field(name: &SectionName) -> [u8; NAME_FIELD_LEN] {
    let mut field = [0u8; NAME_FIELD_LEN];
    field[..name.as_str().len()].copy_from_slice(name.as_str().as_bytes());
    field
}

fn parse_name_field(field: &[u8]) -> Result<SectionName, Miss> {
    let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    if field[end..].iter().any(|&b| b != 0) {
        return Err(Miss::Corrupt("garbage after NUL in a section name"));
    }
    let name = str::from_utf8(&field[..end]).map_err(|_| Miss::Corrupt("section name not UTF-8"))?;
    SectionName::new(name).map_err(|_| Miss::Corrupt("section name outside [a-z0-9_-]{1,16}"))
}
