//! Types of libraries that hold a number, a time or an id, and never a text that somebody chose.

use zeroday_ast::{Facts, Library, TypeFact};

pub fn library() -> Library {
    Library::rust("numbers").types(
        &[
            "BigDecimal",
            "BigInt",
            "BigUint",
            "DateTime",
            "Decimal",
            "NaiveDate",
            "NaiveDateTime",
            "NaiveTime",
            "ObjectId",
            "Ulid",
            "Uuid",
        ],
        TypeFact::NoText,
    )
}
