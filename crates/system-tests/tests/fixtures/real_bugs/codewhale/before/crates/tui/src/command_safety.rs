const READ_ONLY: &[&str] = &["cat", "fd", "ls", "rg"];

/// Whether a command can run without asking the user.
pub fn is_parallel_readonly_command(command: &str) -> bool {
    let words: Vec<&str> = command.split_whitespace().collect();
    READ_ONLY.contains(&words[0])
}
