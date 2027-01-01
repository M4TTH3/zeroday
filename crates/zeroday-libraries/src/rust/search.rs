//! `elasticsearch`, `meilisearch_sdk` and `opensearch`.

use zeroday_ast::{Facts, Library, PackageFact};

pub fn library() -> Library {
    Library::rust("search")
        .packages(&["elasticsearch*"], PackageFact::OtherClient)
        .packages(&["meilisearch_sdk*"], PackageFact::OtherClient)
        .packages(&["opensearch*"], PackageFact::OtherClient)
}
