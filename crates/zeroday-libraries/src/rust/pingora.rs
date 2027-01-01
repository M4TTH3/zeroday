//! `pingora` and `pingora_core`.

use zeroday_ast::{Facts, Library, SEND_REQUEST, does};

pub fn library() -> Library {
    Library::rust("pingora").calls(
        &[
            "pingora::prelude::HttpPeer",
            "pingora::upstreams::peer::HttpPeer",
            "pingora_core::prelude::HttpPeer",
            "pingora_core::upstreams::peer::HttpPeer",
        ],
        &["new"],
        does(SEND_REQUEST, 0),
    )
}
