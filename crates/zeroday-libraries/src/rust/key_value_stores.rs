//! `heed`, `redb`, `redis`, `rocksdb` and `sled`.

use zeroday_ast::{
    Facts, Library, PackageFact, READ_FILE, SEND_REQUEST, WRITE_FILE, also_after_a_dot, does,
};

pub fn library() -> Library {
    Library::rust("key_value_stores")
        .calls(&["sled"], &["open"], does(WRITE_FILE, 0))
        .methods(&["sled::Config"], &["path"], does(WRITE_FILE, 1))
        .methods(&["heed::EnvOpenOptions"], &["open"], does(WRITE_FILE, 1))
        .calls(
            &["heed::EnvOpenOptions"],
            &["create"],
            also_after_a_dot(does(WRITE_FILE, 0)),
        )
        .methods(&["redb::Builder"], &["create", "open"], does(WRITE_FILE, 1))
        .calls(
            &["redb::Database"],
            &["create", "open"],
            also_after_a_dot(does(WRITE_FILE, 0)),
        )
        .calls(
            &["redb::ReadOnlyDatabase"],
            &["open"],
            also_after_a_dot(does(READ_FILE, 0)),
        )
        .calls(
            &["rocksdb::DB"],
            &["open_default"],
            also_after_a_dot(does(WRITE_FILE, 0)),
        )
        .calls(
            &["rocksdb::DB"],
            &["destroy", "open", "open_cf", "repair"],
            also_after_a_dot(does(WRITE_FILE, 1)),
        )
        .calls(
            &["rocksdb::DB"],
            &["list_cf", "open_for_read_only"],
            also_after_a_dot(does(READ_FILE, 1)),
        )
        .calls(
            &["redis::Client"],
            &["open"],
            also_after_a_dot(does(SEND_REQUEST, 0)),
        )
        .packages(&["redis*"], PackageFact::OtherClient)
}
