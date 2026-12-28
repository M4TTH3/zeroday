pub fn escape(text: &str) -> String {
    text.replace('<', "&lt;")
}

pub fn bold(text: &str) -> String { // route: own-data
    format!("<b>{text}</b>") // route: own-data
}
