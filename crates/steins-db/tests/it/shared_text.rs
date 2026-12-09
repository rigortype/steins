//! A file's source text is one allocation however many of the salsa input and the parsed tree
//! name it (issue #890): the tree keeps a handle to the input's text, not a copy.

use std::sync::Arc;

use steins_db::{SourceFile, SteinsDatabase, parse};

#[test]
fn the_parsed_tree_reads_the_text_the_input_holds() {
    let db = SteinsDatabase::default();
    let text: Arc<str> = Arc::from("<?php\nfunction f() { return 1; }\n");
    let file = SourceFile::new(&db, "t.php".to_owned(), Arc::clone(&text));

    let tree = parse(&db, file);

    let held = tree.source_from(0).expect("the tree holds the text");
    assert_eq!(held, &*text);
    assert!(std::ptr::eq(held, &*text), "the tree copied the text instead of sharing it");
    assert!(std::ptr::eq(file.text(&db).as_ref(), &*text), "the input copied the text");
}

#[test]
fn a_tree_decoded_from_the_wire_reads_the_same_text() {
    let db = SteinsDatabase::default();
    let file = SourceFile::new(&db, "t.php".to_owned(), "<?php\nclass A {}\n".into());
    let tree = parse(&db, file);

    let bytes = steins_db::wire::to_vec(tree).expect("a tree encodes");
    let decoded: steins_syntax::SourceTree =
        steins_db::wire::from_slice(&bytes).expect("a tree decodes");

    assert_eq!(&decoded, tree);
    assert_eq!(decoded.source_from(0), Some("<?php\nclass A {}\n"));
}
