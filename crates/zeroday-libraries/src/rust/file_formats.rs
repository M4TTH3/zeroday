//! `calamine`, `csv`, `lopdf` and `tantivy`.

use zeroday_ast::{Facts, Library, READ_FILE, WRITE_FILE, also_after_a_dot, does};

pub fn library() -> Library {
    Library::rust("file_formats")
        .calls(
            &["csv::Reader"],
            &["from_path"],
            also_after_a_dot(does(READ_FILE, 0)),
        )
        .methods(&["csv::ReaderBuilder"], &["from_path"], does(READ_FILE, 1))
        .calls(
            &["csv::Writer"],
            &["from_path"],
            also_after_a_dot(does(WRITE_FILE, 0)),
        )
        .methods(&["csv::WriterBuilder"], &["from_path"], does(WRITE_FILE, 1))
        .calls(
            &["calamine"],
            &["open_workbook", "open_workbook_auto"],
            does(READ_FILE, 0),
        )
        .calls(
            &["lopdf::Document", "lopdf::IncrementalDocument"],
            &["load"],
            also_after_a_dot(does(READ_FILE, 0)),
        )
        .methods(
            &["lopdf::Document", "lopdf::IncrementalDocument"],
            &["save"],
            does(WRITE_FILE, 1),
        )
        .calls(
            &["tantivy::Index"],
            &["open_in_dir"],
            also_after_a_dot(does(WRITE_FILE, 0)),
        )
        .calls(&["tantivy::Index"], &["create_in_dir"], does(WRITE_FILE, 0))
}
