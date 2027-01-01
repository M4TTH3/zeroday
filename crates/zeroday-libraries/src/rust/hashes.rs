//! Libraries that make hashes, and numbers out of random bits.

use zeroday_ast::{Facts, Library, PackageFact};

pub fn library() -> Library {
    Library::rust("hashes")
        .packages(
            &[
                "ahash",
                "blake2",
                "blake2b_simd",
                "blake3",
                "crc",
                "crc32fast",
                "digest",
                "fnv",
                "fxhash",
                "hmac",
                "md4",
                "md5",
                "md_5",
                "murmur3",
                "ripemd",
                "rustc_hash",
                "seahash",
                "sha1",
                "sha1_smol",
                "sha2",
                "sha3",
                "siphasher",
                "twox_hash",
                "xxhash_rust",
            ],
            PackageFact::Hashes,
        )
        .packages(
            &[
                "openssl::hash",
                "openssl::sha",
                "ring::digest",
                "ring::hmac",
            ],
            PackageFact::Hashes,
        )
}
