pub fn starts_with(column: &str, text: &str) -> String { // route: own-names
    format!("{column} LIKE '{text}%'") // route: own-names
}

pub fn is_word(text: &str) -> bool {
    text.chars().all(char::is_alphanumeric)
}
