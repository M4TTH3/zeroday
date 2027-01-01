//! Ways to write anything as plain letters: `base64`, `hex` and how addresses escape it.

use zeroday_ast::{CallFact, Facts, Library, PackageFact, is};

pub fn library() -> Library {
    Library::rust("encodings")
        // Base64 also has `+`, `/` and `=`, but no quote, space or `..`.
        .calls(&["base64"], &["encode"], is(&[CallFact::OnlyLetters]))
        .calls(
            &["const_hex"],
            &["encode", "encode_prefixed", "encode_upper"],
            is(&[CallFact::OnlyLetters]),
        )
        .call("faster_hex::hex_string", is(&[CallFact::OnlyLetters]))
        .calls(
            &["hex"],
            &["encode", "encode_upper"],
            is(&[CallFact::OnlyLetters]),
        )
        .packages(&["base64", "data_encoding"], PackageFact::Encodes)
        .calls(
            &["form_urlencoded", "url::form_urlencoded"],
            &["byte_serialize"],
            is(&[CallFact::Escapes]),
        )
        .calls(
            &["urlencoding"],
            &["encode", "encode_binary"],
            is(&[CallFact::Escapes]),
        )
}
