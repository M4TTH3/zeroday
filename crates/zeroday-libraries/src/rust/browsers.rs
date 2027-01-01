//! `chromiumoxide`, `fantoccini`, `headless_chrome` and `thirtyfour`.

use zeroday_ast::{Facts, Library, SEND_REQUEST, does, makes};

pub fn library() -> Library {
    Library::rust("browsers")
        // A browser on the server.
        .methods(
            &[
                "chromiumoxide::Browser",
                "chromiumoxide::Page",
                "fantoccini::Client",
                "headless_chrome::Tab",
                "headless_chrome::browser::Tab",
                "thirtyfour::WebDriver",
            ],
            &["goto", "navigate_to", "new_page"],
            does(SEND_REQUEST, 1),
        )
        .named(&["new_page"], makes("chromiumoxide::Page"))
        .named(&["new_tab"], makes("headless_chrome::Tab"))
}
