//! `serde_json`.

use zeroday_ast::{CallFact, Facts, Library, Passes, is, passes, returns};

pub fn library() -> Library {
    Library::rust("serde_json")
        // The types before the last one are for the text and the reader.
        .calls(
            &["serde_json"],
            &["from_reader", "from_slice", "from_str", "from_value"],
            returns("<.., T> -> Result<T, serde_json::Error>"),
        )
        .calls(
            &["serde_json"],
            &["to_string", "to_string_pretty"],
            returns("Result<String, serde_json::Error>"),
        )
        .call(
            "serde_json::to_value",
            returns("Result<serde_json::Value, serde_json::Error>"),
        )
        .calls(
            &["serde_json"],
            &["to_vec", "to_vec_pretty"],
            returns("Result<Vec<u8>, serde_json::Error>"),
        )
        .calls(
            &["serde_json"],
            &["to_writer", "to_writer_pretty"],
            returns("Result<(), serde_json::Error>"),
        )
        .named(
            &["json!"],
            passes(Passes::All).and(is(&[CallFact::OnlyLooks, CallFact::RunsInputs])),
        )
}
