/// The words in a name, in lowercase. These are `admin` and `password` for `admin_password`,
/// `AdminPassword`, `ADMIN_PASSWORD`, and also for a text such as `admin.password`. A rule that
/// looks for a word misses less than one that looks for a whole name.
///
/// ```
/// use zeroday_sdk::{Code, words};
///
/// /// Whether a function says that it checks something, such as `is_valid_name`.
/// fn is_check(function: Code) -> bool {
///     words(function.name()).any(|word| word.starts_with("valid"))
/// }
/// ```
pub fn words(name: &str) -> impl Iterator<Item = String> {
    let parts = name.split(|letter: char| !letter.is_alphanumeric());
    let parts = parts.flat_map(|part| {
        let mut words = vec![String::new()];
        let mut before = ' ';
        for letter in part.chars() {
            if letter.is_uppercase() && before.is_lowercase() {
                words.push(String::new());
            }
            let word = words.last_mut().expect("there is always one");
            word.extend(letter.to_lowercase());
            before = letter;
        }
        words
    });
    parts.filter(|word| !word.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_has_words() {
        for (name, expected) in [
            ("admin_password", "admin password"),
            ("AdminPassword", "admin password"),
            ("adminPassword2", "admin password2"),
            ("ADMIN_PASSWORD", "admin password"),
            ("__a__b_", "a b"),
            ("auth.user-id/new Name", "auth user id new name"),
            ("APIKey", "apikey"),
            ("", ""),
        ] {
            assert_eq!(
                words(name).collect::<Vec<_>>().join(" "),
                expected,
                "{name}"
            );
        }
    }
}
