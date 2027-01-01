//! `heed`, `redb`, `redis`, `rocksdb` and `sled`.

use zeroday_ast::{Library, PackageFact, READ_FILE, SEND_DATA, WRITE_FILE, does};

pub fn library() -> Library {
    Library::rust("key_value_stores")
        .calls(&["sled"], &["open"], does(WRITE_FILE, 0))
        .methods(&["sled::Config"], &["path"], does(WRITE_FILE, 1))
        .methods(&["heed::EnvOpenOptions"], &["open"], does(WRITE_FILE, 1))
        .calls(
            &["heed::EnvOpenOptions"],
            &["create"],
            does(WRITE_FILE, 0).also_after_a_dot(),
        )
        .methods(&["redb::Builder"], &["create", "open"], does(WRITE_FILE, 1))
        .calls(
            &["redb::Database"],
            &["create", "open"],
            does(WRITE_FILE, 0).also_after_a_dot(),
        )
        .calls(
            &["redb::ReadOnlyDatabase"],
            &["open"],
            does(READ_FILE, 0).also_after_a_dot(),
        )
        .calls(
            &["rocksdb::DB"],
            &["open_default"],
            does(WRITE_FILE, 0).also_after_a_dot(),
        )
        .calls(
            &["rocksdb::DB"],
            &["destroy", "open", "open_cf", "repair"],
            does(WRITE_FILE, 1).also_after_a_dot(),
        )
        .calls(
            &["rocksdb::DB"],
            &["list_cf", "open_for_read_only"],
            does(READ_FILE, 1).also_after_a_dot(),
        )
        .calls(
            &["redis::Client"],
            &["open"],
            does(SEND_DATA, 0).also_after_a_dot(),
        )
        .packages(&["redis*"], PackageFact::OtherClient)
}
