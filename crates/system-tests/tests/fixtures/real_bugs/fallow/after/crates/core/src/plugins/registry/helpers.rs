fn check_plugin_detection(pattern: &str, root: &Path) -> bool {
    let pattern = disk_glob_pattern(pattern);
    let pattern = root.join(pattern.as_ref());
    glob::glob(&pattern.to_string_lossy()).is_ok_and(|mut found| found.next().is_some())
}
