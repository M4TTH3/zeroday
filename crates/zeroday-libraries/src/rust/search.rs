//! `elasticsearch`, `meilisearch_sdk` and `opensearch`.

use zeroday_ast::{About, Library};

pub fn library() -> Library {
    Library::rust("search")
        .packages("elasticsearch", About::OtherClient)
        .packages("meilisearch_sdk", About::OtherClient)
        .packages("opensearch", About::OtherClient)
}
