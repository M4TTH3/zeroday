//! Values of libraries that do what those of Rust do, or only hold such values: `bytes`,
//! `serde_json`, `serde_yaml`, `toml` and `url`.

use zeroday_ast::{Facts, Library, TypeFact};

pub fn library() -> Library {
    Library::rust("values")
        .types(&["BytesMut", "Map", "Url", "Value"], TypeFact::LikeStd)
        .types(&["serde_json::Map"], TypeFact::Map)
        .types(
            &[
                "serde_json::Map",
                "serde_json::Value",
                "serde_yaml::Value",
                "toml::Value",
            ],
            TypeFact::OnlyData,
        )
}
