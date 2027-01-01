//! Values of libraries that do what those of Rust do: `bytes`, `serde_json` and `url`.

use zeroday_ast::{Facts, Library, TypeFact};

pub fn library() -> Library {
    Library::rust("values")
        .types(&["BytesMut", "Map", "Url", "Value"], TypeFact::LikeStd)
        .types(&["serde_json::Map"], TypeFact::Map)
}
