//! The artifact container: round-trip, seeking, and the promise that every
//! way a file can be wrong comes back as a `Miss`, never a panic.

use std::io::Write;
use std::path::PathBuf;

use steins_gen::{
    ArtifactBuilder, ArtifactReader, ArtifactWriter, DecodeBudget, Miss, SCHEMA_VERSION,
    SectionName,
};

/// A throwaway directory under the OS temp dir, cleaned on drop.
struct TempDir {
    dir: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "steins-gen-container-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn sec(name: &str) -> SectionName {
    SectionName::new(name).unwrap()
}

/// Three sections written, then a fresh artifact file on disk.
fn sample_artifact(dir: &TempDir, file: &str) -> PathBuf {
    let mut builder = ArtifactBuilder::new();
    builder.section(sec("symbols"), b"the symbol bytes".to_vec()).unwrap();
    builder.section(sec("summaries"), vec![0xAB; 4096]).unwrap();
    builder.section(sec("empty"), Vec::new()).unwrap();
    let path = dir.path(file);
    builder.write_to(&path).unwrap();
    path
}

#[test]
fn round_trip_reads_every_section_by_name() {
    let dir = TempDir::new("round-trip");
    let path = sample_artifact(&dir, "a.pkg");
    let mut reader = ArtifactReader::open(&path, DecodeBudget::default()).unwrap();
    let names: Vec<String> = reader.sections().map(|n| n.as_str().to_owned()).collect();
    assert_eq!(names, ["symbols", "summaries", "empty"]);
    assert_eq!(reader.section(&sec("symbols")).unwrap(), b"the symbol bytes");
    assert_eq!(reader.section(&sec("summaries")).unwrap(), vec![0xAB; 4096]);
    assert_eq!(reader.section(&sec("empty")).unwrap(), Vec::<u8>::new());
    assert_eq!(reader.section_len(&sec("summaries")), Some(4096));
    assert!(reader.has_section(&sec("symbols")));
    assert!(!reader.has_section(&sec("absent")));
}

/// The sub-range primitive (issue #487): a window into one section reads
/// exactly its bytes, and every way the window can lie about its bounds — a
/// range past the section's end, an offset past it with zero length asked, an
/// arithmetic overflow, an absent section — is a `Miss`, never an
/// out-of-section read.
#[test]
fn section_slice_reads_windows_and_refuses_ranges_outside() {
    let dir = TempDir::new("slice");
    let path = sample_artifact(&dir, "a.pkg");
    let mut reader = ArtifactReader::open(&path, DecodeBudget::default()).unwrap();
    assert_eq!(reader.section_slice(&sec("symbols"), 0, 3).unwrap(), b"the");
    assert_eq!(reader.section_slice(&sec("symbols"), 4, 6).unwrap(), b"symbol");
    assert_eq!(reader.section_slice(&sec("symbols"), 16, 0).unwrap(), Vec::<u8>::new());
    assert_eq!(reader.section_slice(&sec("empty"), 0, 0).unwrap(), Vec::<u8>::new());
    // A full-section window and `section` agree byte for byte.
    assert_eq!(reader.section_slice(&sec("summaries"), 0, 4096).unwrap(), vec![0xAB; 4096]);
    for (offset, len) in [(0, 17), (16, 1), (17, 0), (u64::MAX, 1), (1, u64::MAX)] {
        assert!(
            reader.section_slice(&sec("symbols"), offset, len).is_err(),
            "({offset}, {len}) lies outside the section"
        );
    }
    assert!(matches!(
        reader.section_slice(&sec("absent"), 0, 0),
        Err(Miss::AbsentSection(_))
    ));
}

/// Sections read out of write order too — the directory is the access path,
/// not the byte order.
#[test]
fn sections_read_in_any_order() {
    let dir = TempDir::new("any-order");
    let path = sample_artifact(&dir, "a.pkg");
    let mut reader = ArtifactReader::open(&path, DecodeBudget::default()).unwrap();
    assert_eq!(reader.section(&sec("empty")).unwrap(), Vec::<u8>::new());
    assert_eq!(reader.section(&sec("symbols")).unwrap(), b"the symbol bytes");
    assert_eq!(reader.section(&sec("symbols")).unwrap(), b"the symbol bytes");
}

/// Seeking means seeking: scribbling over one section's payload does not
/// disturb reads of the others, because nothing decodes what it wasn't asked
/// for.
#[test]
fn one_corrupt_section_leaves_the_others_readable() {
    let dir = TempDir::new("scribble");
    let path = sample_artifact(&dir, "a.pkg");
    let mut bytes = std::fs::read(&path).unwrap();
    let payload_start = 16 + 3 * 32; // header + directory
    for b in &mut bytes[payload_start + 16..payload_start + 16 + 4096] {
        *b ^= 0xFF; // ruin "summaries", leave "symbols" and "empty" alone
    }
    std::fs::write(&path, &bytes).unwrap();
    let mut reader = ArtifactReader::open(&path, DecodeBudget::default()).unwrap();
    assert_eq!(reader.section(&sec("symbols")).unwrap(), b"the symbol bytes");
    assert_eq!(reader.section(&sec("empty")).unwrap(), Vec::<u8>::new());
    assert_eq!(reader.section(&sec("summaries")).unwrap(), vec![0x54; 4096]);
}

#[test]
fn empty_container_round_trips() {
    let dir = TempDir::new("empty");
    let path = dir.path("a.pkg");
    ArtifactBuilder::new().write_to(&path).unwrap();
    let reader = ArtifactReader::open(&path, DecodeBudget::default()).unwrap();
    assert_eq!(reader.sections().count(), 0);
}

#[test]
fn schema_mismatch_is_a_miss() {
    let dir = TempDir::new("schema");
    let path = sample_artifact(&dir, "a.pkg");
    let mut bytes = std::fs::read(&path).unwrap();
    let foreign = SCHEMA_VERSION + 1;
    bytes[8..12].copy_from_slice(&foreign.to_le_bytes());
    std::fs::write(&path, &bytes).unwrap();
    match ArtifactReader::open(&path, DecodeBudget::default()) {
        Err(Miss::SchemaMismatch { found }) if found == foreign => {}
        other => panic!("expected SchemaMismatch, got {:?}", other.map(|_| ())),
    }
}

#[test]
fn foreign_magic_is_a_miss() {
    let dir = TempDir::new("magic");
    let path = sample_artifact(&dir, "a.pkg");
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[0] = b'X';
    std::fs::write(&path, &bytes).unwrap();
    assert!(matches!(ArtifactReader::open(&path, DecodeBudget::default()), Err(Miss::BadMagic)));
}

/// Every truncation point — mid-magic, mid-header, mid-directory,
/// mid-payload — is a miss, and none of them panics.
#[test]
fn truncation_at_every_length_is_a_miss_never_a_panic() {
    let dir = TempDir::new("truncate");
    let path = sample_artifact(&dir, "a.pkg");
    let full = std::fs::read(&path).unwrap();
    for len in 0..full.len() {
        let cut = dir.path("cut.pkg");
        std::fs::write(&cut, &full[..len]).unwrap();
        assert!(
            ArtifactReader::open(&cut, DecodeBudget::default()).is_err(),
            "a file truncated to {len} of {} bytes must miss",
            full.len()
        );
    }
}

#[test]
fn trailing_garbage_is_a_miss() {
    let dir = TempDir::new("trailing");
    let path = sample_artifact(&dir, "a.pkg");
    let mut bytes = std::fs::read(&path).unwrap();
    bytes.push(0);
    std::fs::write(&path, &bytes).unwrap();
    assert!(ArtifactReader::open(&path, DecodeBudget::default()).is_err());
}

#[test]
fn garbage_file_is_a_miss() {
    let dir = TempDir::new("garbage");
    let path = dir.path("junk.pkg");
    let junk: Vec<u8> = (0u32..4096).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
    std::fs::write(&path, &junk).unwrap();
    assert!(ArtifactReader::open(&path, DecodeBudget::default()).is_err());
}

#[test]
fn absent_file_is_a_miss() {
    let dir = TempDir::new("absent-file");
    assert!(ArtifactReader::open(&dir.path("never.pkg"), DecodeBudget::default()).is_err());
}

/// A directory whose offsets lie — a hole between sections — is corrupt,
/// even though every range is in bounds.
#[test]
fn lying_directory_offsets_are_a_miss() {
    let dir = TempDir::new("lying-dir");
    let path = dir.path("a.pkg");
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"steinsgn");
    bytes.extend_from_slice(&SCHEMA_VERSION.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    let mut name = [0u8; 16];
    name[..3].copy_from_slice(b"sym");
    bytes.extend_from_slice(&name);
    bytes.extend_from_slice(&56u64.to_le_bytes()); // real payload starts at 48
    bytes.extend_from_slice(&8u64.to_le_bytes());
    bytes.extend_from_slice(&[0u8; 16]); // 8 of hole + 8 of "payload"
    assert!(ArtifactReader::open(&path, DecodeBudget::default()).is_err()); // absent yet
    std::fs::write(&path, &bytes).unwrap();
    assert!(matches!(
        ArtifactReader::open(&path, DecodeBudget::default()),
        Err(Miss::Corrupt(_))
    ));
}

/// The allocation ceiling is checked before anything is read: a file over
/// budget is refused at open.
#[test]
fn over_budget_file_is_a_miss() {
    let dir = TempDir::new("budget");
    let path = sample_artifact(&dir, "a.pkg");
    let tiny = DecodeBudget { max_file_bytes: 64 };
    assert!(matches!(
        ArtifactReader::open(&path, tiny),
        Err(Miss::OverBudget { ceiling: 64, .. })
    ));
}

#[test]
fn absent_section_is_a_miss() {
    let dir = TempDir::new("absent-section");
    let path = sample_artifact(&dir, "a.pkg");
    let mut reader = ArtifactReader::open(&path, DecodeBudget::default()).unwrap();
    assert!(matches!(reader.section(&sec("folds")), Err(Miss::AbsentSection(_))));
}

#[test]
fn duplicate_section_is_rejected_at_build() {
    let mut builder = ArtifactBuilder::new();
    builder.section(sec("symbols"), b"a".to_vec()).unwrap();
    assert!(builder.section(sec("symbols"), b"b".to_vec()).is_err());
}

/// The streaming writer lays down the builder's exact bytes — same header,
/// same directory, same sections — whether a section is empty, small or big,
/// and whether it arrives in one write or many.
#[test]
fn streamed_artifact_is_byte_identical_to_the_builders() {
    let dir = TempDir::new("streamed");
    let sections: Vec<(&str, Vec<u8>)> = vec![
        ("symbols", b"the symbol bytes".to_vec()),
        ("empty", Vec::new()),
        ("summaries", (0..200_000u32).map(|i| (i % 251) as u8).collect()),
        ("last", vec![7; 3]),
    ];
    let mut builder = ArtifactBuilder::new();
    for (name, bytes) in &sections {
        builder.section(sec(name), bytes.clone()).unwrap();
    }
    let built = dir.path("built.pkg");
    builder.write_to(&built).unwrap();

    let streamed = dir.path("streamed.pkg");
    let names: Vec<SectionName> = sections.iter().map(|(n, _)| sec(n)).collect();
    let mut writer = ArtifactWriter::create(&streamed, &names).unwrap();
    for (_, bytes) in &sections {
        writer
            .write_section(|out| {
                for chunk in bytes.chunks(4093) {
                    out.write_all(chunk)?;
                }
                Ok(())
            })
            .unwrap();
    }
    writer.finish().unwrap();
    assert_eq!(std::fs::read(&built).unwrap(), std::fs::read(&streamed).unwrap());
}

#[test]
fn streamed_artifact_with_no_sections_matches_the_builders() {
    let dir = TempDir::new("streamed-empty");
    let built = dir.path("built.pkg");
    ArtifactBuilder::new().write_to(&built).unwrap();
    let streamed = dir.path("streamed.pkg");
    ArtifactWriter::create(&streamed, &[]).unwrap().finish().unwrap();
    assert_eq!(std::fs::read(&built).unwrap(), std::fs::read(&streamed).unwrap());
}

/// A writer that is short a declared section, or asked for one too many, or
/// declared a name twice, says so instead of writing a file the reader would
/// call corrupt.
#[test]
fn streamed_artifact_refuses_a_section_count_that_disagrees_with_its_names() {
    let dir = TempDir::new("streamed-count");
    let names = [sec("a"), sec("b")];
    let mut short = ArtifactWriter::create(&dir.path("short.pkg"), &names).unwrap();
    short.write_section(|out| out.write_all(b"x")).unwrap();
    assert!(short.finish().is_err());

    let mut long = ArtifactWriter::create(&dir.path("long.pkg"), &names).unwrap();
    long.write_section(|out| out.write_all(b"x")).unwrap();
    long.write_section(|out| out.write_all(b"y")).unwrap();
    assert!(long.write_section(|out| out.write_all(b"z")).is_err());

    let twice = ArtifactWriter::create(&dir.path("twice.pkg"), &[sec("a"), sec("a")]);
    assert!(twice.is_err());
}

/// The name is `O_EXCL` like the builder's: a streamed write never reaches an
/// inode that is already there.
#[test]
fn streamed_artifact_never_overwrites_an_existing_file() {
    let dir = TempDir::new("streamed-excl");
    let path = sample_artifact(&dir, "a.pkg");
    let err = ArtifactWriter::create(&path, &[]).err().expect("the name is taken");
    assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
}

/// A spill hands back what was written to it, in order, and leaves nothing
/// behind whether it was read or dropped unread.
#[test]
fn a_spill_round_trips_and_removes_itself() {
    let dir = TempDir::new("spill");
    let names = [sec("a")];
    let mut writer = ArtifactWriter::create(&dir.path("a.pkg"), &names).unwrap();
    let mut read = writer.spill().unwrap();
    let mut unread = writer.spill().unwrap();
    assert!(read.is_empty());
    let bytes: Vec<u8> = (0..300_000u32).map(|i| (i % 253) as u8).collect();
    read.write_all(&bytes).unwrap();
    unread.write_all(b"never read").unwrap();
    assert_eq!(read.len(), bytes.len() as u64);
    let mut out = Vec::new();
    read.copy_to(&mut out).unwrap();
    assert_eq!(out, bytes);
    drop(unread);
    let left: Vec<String> = std::fs::read_dir(&dir.dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(left, ["a.pkg"]);
}
