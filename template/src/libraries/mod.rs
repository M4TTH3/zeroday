//! What the libraries that we use do with data, for those that zeroday does not know.

use zeroday::sdk::Library;

/// Write one file for each library, and add it here. For a library called `billing`, that is
/// `mod billing;` above, and `billing::library()` in this list. Arguments count from 0, and the
/// value before a dot counts too.
///
/// ```ignore
/// use zeroday::sdk::{Library, sends_to};
///
/// pub fn library() -> Library {
///     Library::rust("billing").method("billing::Client::fetch", sends_to(1))
/// }
/// ```
///
/// For a macro that checks something and ends the function, say what code it stands for, as in
/// `.macro_means("billing::check!($ok, $message..)", "if !$ok { return Err($message); }")`.
pub fn all() -> Vec<Library> {
    vec![]
}
