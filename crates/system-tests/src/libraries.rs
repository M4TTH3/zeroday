//! Library files, written like those of a user. Nobody has a library called `billing`.

use zeroday::sdk::{
    Concept, Library, READ_FILE, RUN_PROGRAM, RUN_SQL, SEND_REQUEST, WRITE_FILE, adds, does,
    does_not, empties, gives_itself, passes_nothing_on, passes_on, returns, safe_for,
    safe_in_url_query, sends_to,
};

/// What only the files of this user do.
pub const SPEND_MONEY: Concept = Concept::new("spend-money");

pub fn all() -> Vec<Library> {
    vec![
        Library::rust("billing")
            .method("billing::Client::fetch", sends_to(1))
            .method("billing::Client::refund", does(SPEND_MONEY, 1))
            .call(
                "billing::clean_url",
                passes_on(0).and(safe_for(SEND_REQUEST)),
            ),
        // Says something else about a call of the file above.
        Library::rust("invoices").method("billing::Client::fetch", does(SPEND_MONEY, 1)),
        // About the code of the project, and about libraries that we know.
        Library::rust("shop")
            .call("crate::text::count", passes_nothing_on())
            .call("crate::text::refill", empties(0))
            .call("ureq::head", does_not(SEND_REQUEST)),
        // One way to make a text safe for each of our rules.
        Library::rust("cleaners")
            .call("clean::sql", safe_for(RUN_SQL))
            .call("clean::path", safe_for(READ_FILE).and(safe_for(WRITE_FILE)))
            .call("clean::program", safe_for(RUN_PROGRAM))
            .call("clean::address", safe_for(SEND_REQUEST))
            .call("crate::run_raw", does(RUN_SQL, 0)),
        // Only about the results, and not about what else these do.
        Library::rust("rows")
            .call("crate::insert", passes_nothing_on())
            .call("billing::render", passes_nothing_on())
            .call("billing::sql!", passes_on(0))
            .call("billing::query", does(RUN_SQL, 0)),
        // A trait of the library.
        Library::rust("fetch").method("billing::Fetch::fetch", sends_to(1)),
        // What a library adds to the types of others.
        Library::rust("adds")
            .method("billing::Run::run_on", does(RUN_SQL, 0))
            .method("billing::Run::quoted", safe_for(RUN_SQL))
            .method("billing::Run::rows", passes_nothing_on()),
        // Calls that give the same value again.
        Library::rust("again")
            .method(
                "billing::Pool::acquire",
                returns("Result<billing::Conn, billing::Error>"),
            )
            .method("billing::Conn::quote", safe_for(RUN_SQL))
            .method("billing::Conn::with_timeout", gives_itself())
            .method("billing::Explain::explain", gives_itself()),
        // Names that are easy to mix up, and what no other file here says.
        Library::rust("names")
            .harmless_types(&["crate::Id"])
            .call("billing::pay", does(RUN_SQL, 0))
            .call("acme::billing::pay", passes_on(0))
            .call("billing::escape", safe_in_url_query())
            .method("billing::Client::quote", safe_for(RUN_SQL)),
        // Each makes a text safe, and other calls only look like these.
        Library::rust("quotes")
            .call("billing::quote", safe_for(RUN_SQL))
            .call("billing::clean!", safe_for(RUN_SQL))
            .method("billing::Client::quote", safe_for(RUN_SQL))
            .method("shop::Buyer::quote", safe_for(RUN_SQL)),
        // The same call under two names.
        Library::rust("twice")
            .call("crate::text::quote", passes_nothing_on())
            .call("crate::quote", passes_on(0)),
        Library::rust("first").call("first::text::count", passes_nothing_on()),
        // What matters here is what comes out.
        Library::rust("types")
            .call(
                "shop::connect",
                returns("Result<reqwest::Client, shop::Error>"),
            )
            .call("shop::page", returns("u32")),
        Library::rust("half").call("shop::connect", returns("Result<reqwest::Client")),
        // Nothing has any of these.
        Library::rust("typo")
            .method("billing::Client::fecth", sends_to(1))
            .call("crate::text::cuont", passes_nothing_on())
            .harmless_types(&["billing::Idd"]),
        // These are there, but not like this.
        Library::rust("wrong")
            .method("billing::Client::fetch", sends_to(2))
            .call("billing::Client::store", adds(1).to(0))
            .method("billing::quote", passes_on(0))
            .call("billing::sql", does(RUN_SQL, 0))
            .method("billing::Client::get", sends_to(1))
            .method("billing::Client::quote", safe_for(RUN_SQL)),
        // Macros that can leave the function.
        Library::rust("checks")
            .macro_means(
                "billing::check!($ok, $message..)",
                "if !$ok { return Err($message); }",
            )
            .macro_means(
                "billing::same!($left, $right)",
                "if $left != $right { return Err(()); }",
            )
            .macro_means(
                "billing::get!($x)",
                "match $x { Some(value) => value, None => return None }",
            )
            .macro_means("billing::give!($x)", "return $x"),
        // The same again, once as a call.
        Library::rust("check_again").macro_means("billing::check!($ok)", "if !$ok { panic!() }"),
        Library::rust("check_call").call("billing::check!", passes_nothing_on()),
        // One macro of the project with two names, and only one entry is right.
        Library::rust("opposites")
            .macro_means("crate::check!($ok)", "if !$ok { return Err(()); }")
            .macro_means("shop::check!($bad)", "if $bad { return Err(()); }"),
        // This is no code that a macro can stand for.
        Library::rust("loops").macro_means("billing::each!($x)", "for one in $x { return one; }"),
        // Nothing has the first one, and the second one has other inputs.
        Library::rust("no_macro")
            .macro_means("billing::chek!($ok)", "if !$ok { panic!() }")
            .macro_means("billing::check!($ok)", "if !$ok { panic!() }"),
        // Something else than what we know.
        Library::rust("other_ensure").macro_means(
            "anyhow::ensure!($bad, $message..)",
            "if $bad { return Err($message); }",
        ),
        // Checks that not every build has.
        Library::rust("debug_check").macro_means(
            "billing::check!($ok, $message..)",
            "if cfg!(debug_assertions) { if !$ok { return Err($message); } }",
        ),
        Library::rust("cfg_check").macro_means(
            "billing::check!($ok, $message..)",
            "{ #[cfg(debug_assertions)] if !$ok { return Err($message); } }",
        ),
        // Nothing runs after this one.
        Library::rust("stops").macro_means("billing::stop!()", "return"),
        // Says yes if both are not the same.
        Library::rust("yes_if_other")
            .macro_means("billing::same!($a, $b)", "if !($a == $b) { return true; }"),
        Library::rust("same")
            .macro_means("billing::same!($a, $b)", "if $a != $b { return Err(()); }"),
        // An input that several branches have.
        Library::rust("branches").macro_means(
            "billing::pick!($one, $two, $x)",
            "if $one { $x } else if $two { $x } else { $x }",
        ),
        // Our entry for this macro says that it can leave.
        Library::rust("plain_ensure").call("anyhow::ensure!", passes_nothing_on()),
        // A macro of the project.
        Library::rust("own_macro").macro_means("crate::must!($ok)", "if !$ok { return Err(()); }"),
        // Nothing can have this name.
        Library::rust("dots").method("billing.Client.fetch", sends_to(1)),
        // Each is for a call that the code has, and says something for nothing.
        Library::rust("nothing")
            .method("billing::Pool::execute", does(RUN_SQL, 0))
            .method("billing::Query::execute", does(RUN_SQL, 0))
            .call("billing::parse", does_not(RUN_SQL))
            .call("billing::quote", safe_for(Concept::new("run-sqll")))
            .call("billing::connect", returns("billing::Poll"))
            .call(
                "billing::find",
                returns("Result<billing::Query, billing::Error>"),
            )
            .call("crate::open", returns("billing::Pool")),
    ]
}
