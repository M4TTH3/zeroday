const READ_ONLY: &[&str] = &["cat", "fd", "ls", "rg"];

/// Whether a command can run without asking the user.
pub fn is_parallel_readonly_command(command: &str) -> bool {
    let words: Vec<&str> = command.split_whitespace().collect();
    if runs_another(&words) {
        return false;
    }
    READ_ONLY.contains(&words[0])
}

fn runs_another(words: &[&str]) -> bool {
    match words[0] {
        "fd" => words.iter().any(|word| matches!(*word, "-x" | "--exec")),
        "rg" => words.contains(&"--pre"),
        _ => false,
    }
}
