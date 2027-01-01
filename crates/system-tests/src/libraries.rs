//! Library files, written like those of a user. Nobody has a library called `billing`.

use zeroday::sdk::{
    Concept, Library, READ_FILE, RUN_PROGRAM, RUN_SQL, SEND_DATA, WRITE_FILE, does, does_not,
    empties, passes_nothing_on, passes_on, safe_for, sends_to,
};

/// What only the files of this user do.
pub const SPEND_MONEY: Concept = Concept::new("spend-money");

pub fn all() -> Vec<Library> {
    vec![
        Library::rust("billing")
            .method("billing::Client::fetch", sends_to(1))
            .method("billing::Client::refund", does(SPEND_MONEY, 1))
            .call("billing::clean_url", passes_on(0).and(safe_for(SEND_DATA))),
        // Says something else about a call of the file above.
        Library::rust("invoices").method("billing::Client::fetch", does(SPEND_MONEY, 1)),
        // About the code of the project, and about libraries that we know.
        Library::rust("shop")
            .call("crate::text::count", passes_nothing_on())
            .call("crate::text::refill", empties(0))
            .call("ureq::head", does_not(SEND_DATA)),
        // One way to make a text safe for each of our rules.
        Library::rust("cleaners")
            .call("clean::sql", safe_for(RUN_SQL))
            .call("clean::path", safe_for(READ_FILE).and(safe_for(WRITE_FILE)))
            .call("clean::program", safe_for(RUN_PROGRAM))
            .call("clean::address", safe_for(SEND_DATA))
            .call("crate::run_raw", does(RUN_SQL, 0)),
        // Nothing has any of these.
        Library::rust("typo")
            .method("billing::Client::fecth", sends_to(1))
            .call("crate::text::cuont", passes_nothing_on()),
    ]
}
