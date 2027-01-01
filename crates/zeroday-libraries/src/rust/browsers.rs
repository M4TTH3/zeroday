//! `chromiumoxide`, `fantoccini`, `headless_chrome` and `thirtyfour`.

use zeroday_ast::{Library, SEND_DATA, does, makes};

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
            does(SEND_DATA, 1),
        )
        .any_method("new_page", makes("chromiumoxide::Page"))
        .any_method("new_tab", makes("headless_chrome::Tab"))
}
