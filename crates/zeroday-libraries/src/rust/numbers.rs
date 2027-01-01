//! Types of libraries that hold a number, a time or an id, and never a text that somebody chose.
//! Also what reads a number out of bytes, if its name alone does not say so.

use zeroday_ast::{CallFact, Facts, Library, TypeFact, is};

pub fn library() -> Library {
    Library::rust("numbers")
        .types(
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
        .calls(
            &["leb128::read"],
            &["signed", "unsigned"],
            is(&[CallFact::ReadsNumber]),
        )
        .calls(
            &["unsigned_varint::decode"],
            &["u128", "u32", "u64", "usize"],
            is(&[CallFact::ReadsNumber]),
        )
}
